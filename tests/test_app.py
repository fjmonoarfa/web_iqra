import json
import os
import tempfile
import unittest

# Configure isolated test DB before importing app
_tmp_db = tempfile.NamedTemporaryFile(suffix=".db", delete=False)
_tmp_db.close()
os.environ["IQRA_DB_PATH"] = _tmp_db.name

import app as iqra_app
import audio_engine
import db


class IqraHTMXTestCase(unittest.TestCase):
    @classmethod
    def tearDownClass(cls):
        if os.path.exists(_tmp_db.name):
            os.remove(_tmp_db.name)

    def setUp(self):
        if os.path.exists(_tmp_db.name):
            os.remove(_tmp_db.name)
        db.init_db()
        iqra_app.app.config["TESTING"] = True
        self.client = iqra_app.app.test_client()

    def test_all_182_pages_present_and_valid(self):
        expected = {1: 32, 2: 30, 3: 30, 4: 30, 5: 30, 6: 30}
        for jilid, count in expected.items():
            data = iqra_app.load_jilid_data(jilid)
            self.assertEqual(len(data["halaman"]), count)
            for idx, page in enumerate(data["halaman"], start=1):
                self.assertEqual(page["jilid"], jilid)
                self.assertEqual(page["halaman"], idx)
                self.assertGreater(len(page["baris"]), 0)

    def test_home_full_and_htmx_partial(self):
        res = self.client.get("/")
        self.assertEqual(res.status_code, 200)
        html = res.get_data(as_text=True)
        self.assertIn("Iqra Digital Mushaf", html)
        self.assertIn("htmx.min.js", html)
        self.assertIn("Iqra 1", html)
        self.assertIn("Iqra 6", html)

        res_hx = self.client.get("/", headers={"HX-Request": "true", "HX-Target": "app-main"})
        self.assertEqual(res_hx.status_code, 200)
        partial = res_hx.get_data(as_text=True)
        self.assertNotIn("<!DOCTYPE html>", partial)
        self.assertIn("jilid-grid", partial)

    def test_reader_navigation_and_last_read_bookmark(self):
        res = self.client.get("/belajar/2/5")
        self.assertEqual(res.status_code, 200)
        html = res.get_data(as_text=True)
        self.assertIn("Iqra 2 • Hal. 5", html)
        self.assertIn('dir="rtl"', html)

        settings = db.get_settings()
        self.assertEqual(settings["last_jilid"], 2)
        self.assertEqual(settings["last_halaman"], 5)

        # HTMX navigation partial
        res_hx = self.client.get(
            "/belajar/3/12",
            headers={"HX-Request": "true", "HX-Target": "app-main"},
        )
        self.assertEqual(res_hx.status_code, 200)
        self.assertNotIn("<!DOCTYPE html>", res_hx.get_data(as_text=True))
        self.assertIn("Iqra 3 • Hal. 12", res_hx.get_data(as_text=True))

    def test_block_tap_santri_audio_vs_ustadz_pointer(self):
        # Default: Mode Santri (audio)
        res = self.client.post("/hx/block-tap/1/1/b2-k1")
        self.assertEqual(res.status_code, 200)
        self.assertIn("is-active", res.get_data(as_text=True))
        trig = json.loads(res.headers["HX-Trigger"])
        self.assertIn("iqraPlayAudio", trig)
        self.assertEqual(trig["iqraPlayAudio"]["blockId"], "b2-k1")

        # Switch to Mode Ustadz (pointer) via HTMX settings
        res_set = self.client.post(
            "/hx/settings",
            data={
                "current_jilid": "1",
                "current_halaman": "1",
                "theme": "dark",
                "font_scale": "3",
                "interaction_mode": "pointer",
                "audio_speed": "0.75",
                "show_latin": "1",
            },
        )
        self.assertEqual(res_set.status_code, 200)
        self.assertIn("Mode Ustadz (Simak)", res_set.get_data(as_text=True))

        # Tap block toggles repeat mark in SQLite
        res_tap1 = self.client.post("/hx/block-tap/1/1/b2-k1")
        self.assertEqual(res_tap1.status_code, 200)
        self.assertIn("is-repeat", res_tap1.get_data(as_text=True))
        self.assertIn("b2-k1", db.get_flagged_blocks(1, 1))

        # Tap again unflags
        res_tap2 = self.client.post("/hx/block-tap/1/1/b2-k1")
        self.assertEqual(res_tap2.status_code, 200)
        self.assertNotIn("is-repeat", res_tap2.get_data(as_text=True))
        self.assertNotIn("b2-k1", db.get_flagged_blocks(1, 1))

    def test_page_status_notes_drawer_and_ulang_filter(self):
        # Mark page as repeat
        res_rep = self.client.post("/hx/page-status/1/4", data={"status": "repeat"})
        self.assertEqual(res_rep.status_code, 200)
        self.assertIn("Perlu Ulang", res_rep.get_data(as_text=True))

        # Save evaluation note
        res_note = self.client.post("/hx/page-note/1/4", data={"note": "Latih huruf Ja dan Ha"})
        self.assertEqual(res_note.status_code, 200)
        self.assertIn("Latih huruf Ja dan Ha", res_note.get_data(as_text=True))

        # Check /ulang page lists it
        res_ulang = self.client.get("/ulang")
        self.assertEqual(res_ulang.status_code, 200)
        self.assertIn("Hal. 4", res_ulang.get_data(as_text=True))
        self.assertIn("Latih huruf Ja dan Ha", res_ulang.get_data(as_text=True))

        # Mark page as lulus
        res_lulus = self.client.post("/hx/page-status/1/4", data={"status": "lulus"})
        self.assertEqual(res_lulus.status_code, 200)
        self.assertIn("✓ Lulus", res_lulus.get_data(as_text=True))

        # Drawer shows status-lulus on tile 4
        res_drawer = self.client.get("/hx/drawer/1?current=4")
        self.assertEqual(res_drawer.status_code, 200)
        self.assertIn("status-lulus", res_drawer.get_data(as_text=True))

    def test_theme_and_font_scale_htmx_controls(self):
        res_t = self.client.post("/hx/toggle-theme")
        self.assertEqual(res_t.status_code, 200)
        self.assertIn("☀", res_t.get_data(as_text=True))

        res_f = self.client.post("/hx/font-scale", data={"delta": "1"})
        self.assertEqual(res_f.status_code, 200)
        self.assertEqual(db.get_settings()["font_scale"], 3)

    def test_makhraj_and_pwa_endpoints(self):
        for path in ("/makhraj", "/manifest.json", "/sw.js", "/referensi-pdf"):
            with self.client.get(path) as res:
                self.assertEqual(res.status_code, 200)

    def test_indonesian_phonetic_and_audio_style_setting(self):
        self.assertEqual(audio_engine.to_indonesian_phonetic("A = A"), "a")
        self.assertEqual(audio_engine.to_indonesian_phonetic("BA TA = BATA"), "ba, ta, bata")
        self.assertEqual(audio_engine.to_indonesian_phonetic("SHO 'A ZHO"), "sho, a, zho")
        self.assertEqual(audio_engine.to_indonesian_phonetic("BAA"), "baaa")

        res = self.client.post(
            "/hx/settings",
            data={
                "current_jilid": "1",
                "current_halaman": "1",
                "theme": "cream",
                "font_scale": "2",
                "interaction_mode": "audio",
                "audio_speed": "1.0",
                "audio_style": "id_female",
            },
        )
        self.assertEqual(res.status_code, 200)
        self.assertEqual(db.get_settings()["audio_style"], "id_female")
        self.assertIn("style=id_female", res.get_data(as_text=True))

    def test_first_open_tribute_modal_and_ack(self):
        # First visit auto-displays tribute modal
        res_first = self.client.get("/")
        self.assertEqual(res_first.status_code, 200)
        self.assertIn("Mengenang Jasa K.H. As'ad Humam", res_first.get_data(as_text=True))

        # Acknowledge modal via HTMX
        res_ack = self.client.post("/hx/tribute/ack")
        self.assertEqual(res_ack.status_code, 200)
        self.assertEqual(res_ack.get_data(as_text=True), "")
        self.assertTrue(db.get_settings()["seen_tribute"])

        # Subsequent visit does not auto-open modal
        res_second = self.client.get("/")
        self.assertEqual(res_second.status_code, 200)
        self.assertNotIn("Mengenang Jasa K.H. As'ad Humam", res_second.get_data(as_text=True))

        # Manual reopen via HTMX works anytime
        res_open = self.client.get("/hx/tribute")
        self.assertEqual(res_open.status_code, 200)
        self.assertIn("Mengenang Jasa K.H. As'ad Humam", res_open.get_data(as_text=True))

    def test_learning_history_and_google_profile_merge(self):
        # Generate guest activity
        self.client.get("/belajar/1/2")
        self.client.post("/hx/page-status/1/2", data={"status": "lulus"})
        self.client.post("/hx/page-note/1/2", data={"note": "Lancar tanpa mengeja"})

        res_hist = self.client.get("/histori")
        self.assertEqual(res_hist.status_code, 200)
        html = res_hist.get_data(as_text=True)
        self.assertIn("Iqra 1 • Hal. 2", html)
        self.assertIn("Ditandai Lulus", html)
        self.assertIn("Lancar tanpa mengeja", html)

        # Home page also displays recent learning history & tribute section
        res_home = self.client.get("/")
        self.assertEqual(res_home.status_code, 200)
        home_html = res_home.get_data(as_text=True)
        self.assertIn("Histori Belajar Terbaru", home_html)
        self.assertIn("Iqra 1 • Hal. 2", home_html)
        self.assertIn("Mengenang Jasa Alm. K.H. As'ad Humam", home_html)

        # Account modal renders
        res_acc = self.client.get("/hx/account")
        self.assertEqual(res_acc.status_code, 200)
        self.assertIn("Sinkronisasi Histori Belajar", res_acc.get_data(as_text=True))

        # Merge guest profile into Google user profile
        g_profile = db.upsert_google_user("123456", "santri@gmail.com", "Ahmad Santri")
        db.merge_guest_profile("default", g_profile)

        merged_hist = db.get_learning_history(g_profile)
        self.assertGreaterEqual(merged_hist["total_events"], 3)
        merged_prog = db.get_page_progress(1, 2, g_profile)
        self.assertEqual(merged_prog["status"], "lulus")
        self.assertEqual(merged_prog["note"], "Lancar tanpa mengeja")

    def test_google_client_secret_json_and_redirect_uri_matching(self):
        cfg = iqra_app.load_google_oauth_config()
        self.assertIsNotNone(cfg)
        self.assertIn("https://iqra.monoarfa.my.id", cfg["redirect_uris"])

        # Behind reverse proxy at https://iqra.monoarfa.my.id -> redirect to Google OAuth with exact registered URI
        res = self.client.get(
            "/auth/google",
            headers={"Host": "iqra.monoarfa.my.id", "X-Forwarded-Proto": "https", "X-Forwarded-Host": "iqra.monoarfa.my.id"},
        )
        self.assertEqual(res.status_code, 302)
        loc = res.headers["Location"]
        self.assertIn("accounts.google.com/o/oauth2/auth", loc)
        self.assertIn("redirect_uri=https%3A%2F%2Fiqra.monoarfa.my.id", loc)

        # Invalid OAuth state at root '/' returns 400 safely
        res_bad = self.client.get("/?code=dummy&state=wrongstate")
        self.assertEqual(res_bad.status_code, 400)


if __name__ == "__main__":
    unittest.main()
