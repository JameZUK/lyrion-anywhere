"""Tests for the demo fake LMS's Slimproto side (no network: a socket pair stands in).

    python3 -m unittest tools/demo/test_fake_lms.py

A client's bytes are untrusted: truncated, oversize or junk frames must never raise, only
end or be ignored. The happy path is a HELO that lists the player and starts its stream, a
SETD that names it, and the close that takes it off the list again.
"""
import copy
import random
import socket
import struct
import sys
import threading
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fake_lms  # noqa: E402

MAC = bytes([0x02, 0x4C, 0x41, 0x00, 0x00, 0x09])
PLAYER = "02:4c:41:00:00:09"


def client_frame(op, body):
    """A player-to-server frame: the opcode, a 4-byte length, the body."""
    return op + struct.pack(">I", len(body)) + body


def helo(mac=MAC):
    # Device id, revision, MAC, then capabilities (enough of a HELO for the fake).
    return client_frame(b"HELO", bytes([12, 0]) + mac + b"\x00" * 10 + b"Model=squeezelite")


def read_frames(data):
    """Split what the server sent into (opcode, payload) pairs."""
    out = []
    while len(data) >= 2:
        n = struct.unpack(">H", data[:2])[0]
        out.append((data[2:6], data[6:2 + n]))
        data = data[2 + n:]
    return out


class SlimTestCase(unittest.TestCase):
    def setUp(self):
        self._players = copy.deepcopy(fake_lms.PLAYERS)
        self._states = copy.deepcopy(fake_lms.STATES)
        self._slim = dict(fake_lms.SLIM)

    def tearDown(self):
        fake_lms.PLAYERS[:] = self._players
        fake_lms.STATES.clear()
        fake_lms.STATES.update(self._states)
        fake_lms.SLIM.clear()
        fake_lms.SLIM.update(self._slim)

    def feed(self, data, chunk=None):
        """Run one connection over `data` (sent in chunks of `chunk` bytes, then closed) and
        return what the server sent back. An exception in the server is raised here."""
        server, client = socket.socketpair()
        client.settimeout(5)
        errors = []

        def run():
            try:
                fake_lms.slim_client(server)
            except BaseException as e:  # noqa: BLE001 - reported to the test
                errors.append(e)

        t = threading.Thread(target=run)
        t.start()
        step = chunk or max(1, len(data))
        try:
            for i in range(0, len(data), step):
                client.sendall(data[i:i + step])
        except OSError:
            pass  # the server may hang up first (an oversize frame)
        client.shutdown(socket.SHUT_WR)
        got = b""
        try:
            while part := client.recv(65536):
                got += part
        except OSError:
            pass
        t.join(5)
        client.close()
        self.assertFalse(t.is_alive(), "the connection never ended")
        if errors:
            raise errors[0]
        return got

    def listed(self, player=PLAYER):
        return [x for x in fake_lms.PLAYERS if x["playerid"] == player]


class FrameParsing(SlimTestCase):
    def test_truncated_header_is_ignored(self):
        for n in range(1, 8):
            with self.subTest(n=n):
                self.assertEqual(self.feed(helo()[:n]), b"")
                self.assertEqual(self.listed(), [])

    def test_truncated_body_is_ignored(self):
        frame = helo()
        for n in (8, 9, 12, len(frame) - 1):
            with self.subTest(n=n):
                self.assertEqual(self.feed(frame[:n]), b"")
                self.assertEqual(self.listed(), [])

    def test_short_helo_is_ignored(self):
        self.assertEqual(self.feed(client_frame(b"HELO", b"\x0c\x00\x02")), b"")
        self.assertEqual(self.listed(), [])

    def test_oversize_frame_ends_the_connection(self):
        data = b"STAT" + struct.pack(">I", (1 << 20) + 1) + b"x" * 64 + helo()
        self.assertEqual(self.feed(data), b"")
        self.assertEqual(self.listed(), [])
        # The largest length taken is 1 MiB; the HELO after such a frame is read.
        big = client_frame(b"STAT", b"\x00" * (1 << 20))
        got = self.feed(big + helo(), chunk=65536)
        self.assertEqual(read_frames(got)[0][0], b"setd")

    def test_maximum_length_field_does_not_raise(self):
        self.assertEqual(self.feed(b"HELO\xff\xff\xff\xff" + b"\x00" * 32), b"")

    def test_unknown_opcodes_and_empty_bodies_are_ignored(self):
        data = client_frame(b"\x00\x00\x00\x00", b"") + client_frame(b"SETD", b"") + client_frame(b"STAT", b"junk")
        self.assertEqual(self.feed(data), b"")

    def test_setd_before_helo_is_ignored(self):
        names = [x["name"] for x in fake_lms.PLAYERS]
        self.feed(client_frame(b"SETD", b"\x00Intruder"))
        self.assertEqual([x["name"] for x in fake_lms.PLAYERS], names)

    def test_junk_never_raises(self):
        rnd = random.Random(20261025)
        for i in range(300):
            data = bytes(rnd.getrandbits(8) for _ in range(rnd.randint(0, 200)))
            if i % 3 == 0:  # junk after a real HELO, so the SETD and later paths are reached too
                data = helo() + data
            if i % 5 == 0:  # a plausible frame with a junk body
                op = rnd.choice([b"HELO", b"SETD", b"STAT", b"BYE!"])
                data += client_frame(op, data[:rnd.randint(0, len(data))])
            with self.subTest(i=i):
                self.feed(data, chunk=rnd.randint(1, 32))
            fake_lms.PLAYERS[:] = copy.deepcopy(self._players)

    def test_frames_split_across_reads_are_joined(self):
        got = self.feed(helo() + client_frame(b"SETD", b"\x00Desk"), chunk=1)
        self.assertEqual([op for op, _ in read_frames(got)], [b"setd", b"strm", b"strm"])


class HappyPath(SlimTestCase):
    def test_helo_lists_the_player_and_starts_its_stream(self):
        server, client = socket.socketpair()
        client.settimeout(5)
        t = threading.Thread(target=fake_lms.slim_client, args=(server,))
        t.start()
        client.sendall(helo())
        got = b""
        while len(read_frames(got)) < 3:
            got += client.recv(65536)
        frames = read_frames(got)
        self.assertEqual(frames[0], (b"setd", b"\x00"))
        (q_op, q), (s_op, s) = frames[1], frames[2]
        self.assertEqual((q_op, q[:1]), (b"strm", b"q"))
        self.assertEqual((s_op, s[:3]), (b"strm", b"s1f"))
        self.assertEqual(struct.unpack(">H", s[18:20])[0], fake_lms.HTTP_PORT)
        self.assertEqual(s[24:], f"GET /stream.mp3?player={PLAYER} HTTP/1.0\r\n\r\n".encode())
        self.assertEqual(len(self.listed()), 1)
        self.assertIn(PLAYER, fake_lms.SLIM)
        st = fake_lms.state_of(PLAYER)
        self.assertEqual(st["mode"], "play")
        self.assertEqual(st["queue"][0]["samplerate"], "96000")
        # SETD names it (cut to 64 characters).
        client.sendall(client_frame(b"SETD", b"\x00" + b"D" * 80 + b"\x00rest"))
        pause = threading.Event()
        for _ in range(100):
            if self.listed()[0]["name"] != "This browser":
                break
            pause.wait(0.02)
        self.assertEqual(self.listed()[0]["name"], "D" * 64)
        # A pause through the queue commands reaches the player as a strm p.
        st["mode"] = "pause"
        fake_lms.slim_follow(PLAYER, "pause", [])
        got = b""
        while not read_frames(got):
            got += client.recv(65536)
        self.assertEqual(read_frames(got)[0][1][:1], b"p")
        # Closing takes it off the list.
        client.close()
        t.join(5)
        self.assertFalse(t.is_alive())
        self.assertEqual(self.listed(), [])
        self.assertNotIn(PLAYER, fake_lms.SLIM)

    def test_strm_frames(self):
        for c in "qpu":
            with self.subTest(c=c):
                s = fake_lms.strm(c)
                self.assertEqual(len(s), 24)
                self.assertEqual(s[:2], c.encode() + b"0")
        s = fake_lms.strm("s", PLAYER)
        self.assertEqual(s[:7], b"s1f????")
        self.assertTrue(s[24:].startswith(b"GET /stream.mp3?player="))
        self.assertEqual(fake_lms.slim_frame(b"strm", b"abc"), b"\x00\x07strmabc")


def ask(*cmd, player=""):
    return fake_lms.answer(player, list(cmd))


def artist_id(name):
    return fake_lms.ARTISTS.index(name) + 1


class ClassicalWorks(unittest.TestCase):
    """LMS 9's works, as LMS 9.1.1 answered them (issue #56): the queries the apps send."""

    def setUp(self):
        self._states = copy.deepcopy(fake_lms.STATES)

    def tearDown(self):
        fake_lms.STATES.clear()
        fake_lms.STATES.update(self._states)

    def test_the_library_others_rely_on_keeps_its_ids(self):
        # The screenshots and the other browser checks name these.
        self.assertEqual(fake_lms.album_row(0)["album"], "Night Ferry")
        self.assertEqual(fake_lms.album_row(6)["album"], "Parallax")
        self.assertEqual(artist_id("The Paper Lanterns"), 11)
        self.assertEqual(fake_lms.TRACKS[0]["id"], 101)
        self.assertEqual(fake_lms.TRACKS[0]["title"], "Harbour Lights")
        n = len(fake_lms.ALBUMS)
        self.assertEqual(len(fake_lms.ALBUM_GENRE), n)
        self.assertEqual(sorted(fake_lms.ADDED), list(range(n)))
        self.assertEqual(ask("albums", 0, 500, "sort:new")["count"], n)
        # A plain album's tracks carry no work, whatever the tags ask for.
        t = ask("titles", 0, 500, "tags:adtlcJKjfxAbh1", "sort:tracknum", "album_id:1")["titles_loop"][0]
        self.assertFalse({"work", "work_id", "grouping", "performance", "composer"} & set(t))

    def test_works_are_listed_by_composer_then_title(self):
        r = ask("works", 0, 50)
        self.assertEqual(r["count"], 3)
        rows = r["works_loop"]
        self.assertEqual([(w["composer"], w["work"]) for w in rows],
                         [(fake_lms.JSB, fake_lms.GV), (fake_lms.LVB, fake_lms.B5), (fake_lms.LVB, fake_lms.B7)])
        self.assertEqual(rows[0]["album_id"], "15,16")
        self.assertEqual(rows[1]["album_id"], "13,14")
        self.assertEqual(rows[2]["album_id"], "13")
        self.assertIsInstance(rows[0]["composer_id"], int)
        self.assertEqual(ask("works", 0, 1)["count"], 3)
        self.assertEqual(len(ask("works", 0, 1)["works_loop"]), 1)
        self.assertEqual([w["work_id"] for w in ask("works", 1, 5)["works_loop"]], [2, 3])

    def test_works_narrowed(self):
        lvb = artist_id(fake_lms.LVB)
        mine = ask("works", 0, 500, f"artist_id:{lvb}", "role_id:COMPOSER")["works_loop"]
        self.assertEqual([w["work_id"] for w in mine], [2, 3])
        # As LMS: the composer's id as text once narrowed, and the one-composer flag.
        self.assertTrue(all(w["composer_id"] == str(lvb) and w["single_composer"] == 1 for w in mine))
        self.assertEqual(ask("works", 0, 500, f"artist_id:{artist_id('Agnes Whitlow')}", "role_id:COMPOSER")["count"], 0)
        self.assertEqual([w["work_id"] for w in ask("works", 0, 50, "search:symph")["works_loop"]], [2, 3])
        self.assertEqual([w["work"] for w in ask("works", 0, 1, "work_id:1")["works_loop"]], [fake_lms.GV])
        # The virtual library leaves out album 15 (one of the Goldberg albums).
        self.assertEqual(ask("works", 0, 50, "library_id:1a2b3c4d")["works_loop"][0]["album_id"], "16")
        self.assertEqual(ask("works", 0, 50, "genre_id:5")["count"], 0)  # Indie has no works
        for junk in ("work_id:x", "work_id:-1", "artist_id:", "search:\u0000", "genre_id:9999"):
            with self.subTest(junk=junk):
                self.assertEqual(ask("works", 0, 50, junk)["works_loop"], [])

    def test_recordings_are_a_row_per_album_and_performance(self):
        rows = ask("albums", 0, 500, "tags:lyaaSSj", "work_id:1")["albums_loop"]
        self.assertEqual([(r["id"], r["performance"]) for r in rows], [(16, ""), (15, "2004"), (15, "2019")])
        # A soloist's album (only its album artist): no artist fields, as LMS.
        self.assertFalse({"artist", "artists", "artist_ids"} & set(rows[0]))
        orch = ask("albums", 0, 500, "tags:lyaaSSj", "work_id:2")["albums_loop"]
        self.assertEqual([r["id"] for r in orch], [13, 14])
        self.assertEqual(orch[0]["artists"], "Lantern Bay Sinfonia,Agnes Whitlow")
        names, ids = orch[0]["artists"].split(","), orch[0]["artist_ids"].split(",")
        self.assertEqual([fake_lms.ARTISTS[int(i) - 1] for i in ids], names)
        self.assertEqual(orch[0]["work_name"], fake_lms.B5)
        self.assertEqual(orch[0]["artwork_track_id"], "1013")
        self.assertEqual(ask("albums", 0, 500, "tags:lyaaSSj", "work_id:99")["albums_loop"], [])
        self.assertEqual(ask("albums", 0, 500, "tags:lyaaSSj", "work_id:x")["albums_loop"], [])

    def test_tracks_carry_work_grouping_performance_and_roles_only_when_asked(self):
        plain = ask("titles", 0, 500, "tags:adtl", "sort:tracknum", "album_id:16")["titles_loop"]
        self.assertFalse({"work", "grouping", "performance", "composer"} & set(plain[0]))
        # LMS's plain artist for a soloist's work is the composer.
        self.assertEqual(plain[0]["artist"], fake_lms.JSB)
        rows = ask("titles", 0, 500, "tags:adtlcJKjfxAbh1", "sort:tracknum", "album_id:16")["titles_loop"]
        self.assertEqual([r.get("work") for r in rows], [fake_lms.GV, fake_lms.GV, None, None, None])
        self.assertEqual([r.get("grouping") for r in rows], [None, None, None, "Preludes, Op. 28", "Preludes, Op. 28"])
        self.assertEqual(rows[0]["work_id"], 1)
        self.assertEqual((rows[0]["composer"], rows[0]["albumartist"]), (fake_lms.JSB, "Theo Brightwater"))
        two = ask("titles", 0, 500, "tags:b1", "sort:tracknum", "album_id:15")["titles_loop"]
        self.assertEqual([r["performance"] for r in two], ["2004"] * 3 + ["2019"] * 3)
        orch = ask("titles", 0, 500, "tags:A", "album_id:13")["titles_loop"][0]
        self.assertEqual((orch["conductor"], orch["band"], orch["trackartist"]), ("Agnes Whitlow", "Lantern Bay Sinfonia", "Lantern Bay Sinfonia"))
        self.assertNotIn("conductor_ids", orch)
        self.assertEqual(ask("titles", 0, 1, "tags:AS", "album_id:13")["titles_loop"][0]["conductor_ids"], str(artist_id("Agnes Whitlow")))

    def test_a_works_tracks_name_no_performance_unless_one_is_asked_for(self):
        # As LMS 9.1.1: `titles work_id:` leaves out the tracks that name a performance.
        ids = lambda *c: [t["id"] for t in ask("titles", 0, 500, "tags:b1", "sort:tracknum", *c)["titles_loop"]]
        self.assertEqual(ids("album_id:15", "work_id:1"), [])
        self.assertEqual(len(ids("album_id:16", "work_id:1")), 2)
        self.assertEqual(len(ids("album_id:15", "work_id:1", "performance:2004")), 3)
        self.assertEqual(len(ids("album_id:15", "work_id:1", "performance:-1")), 6)
        self.assertEqual(len(ids("album_id:13", "work_id:2")), 4)
        self.assertEqual(ids("work_id:-1"), [])

    def test_a_composers_albums_and_roles(self):
        lvb = artist_id(fake_lms.LVB)
        albums = ask("albums", 0, 500, "tags:aljyS", "sort:yearalbum", f"artist_id:{lvb}", "role_id:COMPOSER")["albums_loop"]
        self.assertEqual([a["id"] for a in albums], [14, 13])
        self.assertEqual(ask("albums", 0, 1, f"artist_id:{lvb}", "role_id:CONDUCTOR")["count"], 0)
        self.assertEqual(ask("albums", 0, 1, f"artist_id:{artist_id('Lantern Bay Sinfonia')}", "role_id:BAND")["count"], 1)
        composers = [a["artist"] for a in ask("artists", 0, 50, "role_id:COMPOSER")["artists_loop"]]
        for name in (fake_lms.LVB, fake_lms.JSB, fake_lms.FC):
            self.assertIn(name, composers)
        album_artists = [a["artist"] for a in ask("artists", 0, 50, "role_id:ALBUMARTIST")["artists_loop"]]
        self.assertIn("Theo Brightwater", album_artists)
        self.assertNotIn(fake_lms.LVB, album_artists)
        # A role track names them as LMS credits them (tappable credits).
        t = ask("titles", 0, 1, "tags:AS", f"artist_id:{lvb}", "role_id:COMPOSER")["titles_loop"][0]
        self.assertEqual((t["composer"], t["composer_ids"]), (fake_lms.LVB, str(lvb)))
        # The pop albums are as before.
        self.assertEqual([a["id"] for a in ask("albums", 0, 500, f"artist_id:{artist_id('The Paper Lanterns')}")["albums_loop"]], [1])

    def test_playing_a_work_by_its_track_ids_shows_it_in_the_status(self):
        group = [t["id"] for t in fake_lms.TRACKS if t["album_id"] == 13][:4]
        ask("playlistcontrol", "cmd:load", "track_id:" + ",".join(map(str, group)), player=fake_lms.BEDROOM)
        s = ask("status", "-", 2, "tags:aAlcdeJKjNoqrsTIyxbh1", player=fake_lms.BEDROOM)
        cur = s["playlist_loop"][0]
        self.assertEqual((cur["title"], cur["work"], cur["composer"]), ("I. Allegro con brio", fake_lms.B5, fake_lms.LVB))
        self.assertEqual(s["playlist_tracks"], 4)
        # Without the tags, no work (as LMS).
        self.assertNotIn("work", ask("status", "-", 1, "tags:al", player=fake_lms.BEDROOM)["playlist_loop"][0])
        q = ask("status", 0, 10, "tags:alcdeJKjtb", player=fake_lms.BEDROOM)["playlist_loop"]
        self.assertEqual({r["work"] for r in q}, {fake_lms.B5})


if __name__ == "__main__":
    unittest.main()
