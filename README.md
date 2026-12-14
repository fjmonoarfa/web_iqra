# Iqra Digital Mushaf (Jilid 1–6) — Python Flask + Full HTMX

Aplikasi web pembelajaran membaca Al-Qur'an metode **Iqra (Jilid 1–6)** berbasis **Digital Mushaf** dengan arsitektur **Python Flask + Full HTMX + SQLite + PWA**, mengacu pada spesifikasi `Blueprint_Aplikasi_Web_Iqra_Digital.docx` dan urutan kurikulum Buku Iqro' karya K.H. As'ad Humam.

## Fitur Utama

- **Kurikulum Lengkap Jilid 1–6 (182 Halaman)**:
  - Iqra 1 (32 hal), Iqra 2 (30 hal), Iqra 3 (30 hal), Iqra 4 (30 hal), Iqra 5 (30 hal), Iqra 6 (30 hal).
  - Tata letak baris latihan RTL (`dir="rtl"`) dengan tipografi Arab `Scheherazade New` dan `Plus Jakarta Sans` terbundel lokal.
- **Full HTMX Interactivity**:
  - Navigasi antar-halaman, Page Grid Drawer, Panel Pengaturan, Toggle Tema (`Warm Cream` / `Dark Mode`), Skala Font Arab (4 tingkat), Catatan Evaluasi Guru/Orang Tua, dan Penandaan Blok/Halaman berjalan reaktif tanpa reload halaman penuh.
- **Audio Pelafalan & Mode Simak**:
  - **Mode Santri (Audio)**: Ketuk blok huruf/kata untuk sorotan visual dan audio pelafalan Arab (`edge-tts` + `ffmpeg` silence trim, dengan cache lokal & fallback Web Speech API).
  - **Putar 1 Halaman**: Pembacaan berurutan kanan-ke-kiri dengan sorotan blok otomatis.
  - **Mode Ustadz (Simak)**: Ketuk blok untuk menandai huruf/kata yang perlu diulang santri (warna merah muda) tanpa memutar audio otomatis.
- **Panduan Makhraj Dasar & Filter Latihan Ulang**:
  - Panduan 28 huruf hijaiyah lengkap dengan tempat keluar huruf (*makharijul huruf*) dan contoh audio.
  - Halaman khusus daftar materi yang ditandai *Perlu Latihan Ulang*.
- **Offline-Ready PWA**: Dilengkapi `manifest.json` dan `sw.js`.

## Struktur Direktori

- `app.py` — Aplikasi utama Flask & endpoint HTMX + Audio API
- `db.py` — Penyimpanan progres belajar & pengaturan di SQLite (`iqra_progress.db`)
- `audio_engine.py` — Generator & cache audio pelafalan Arab (`edge-tts` + `ffmpeg`)
- `data/jilid-1.json` .. `data/jilid-6.json` & `data/makhraj.json` — Dataset terstruktur kurikulum
- `templates/` — Template Jinja2 & partial HTMX
- `static/` — CSS tema Digital Mushaf, HTMX lokal, font WOFF2, audio cache, PWA
- `reference/Buku_Iqro_1-6_KH_Asad_Humam.pdf` — Arsip PDF referensi Buku Iqro' Jilid 1–6

## Cara Menjalankan

```bash
pip install -r requirements.txt
python3 app.py
```

Buka browser di `http://localhost:5000`.

## Menjalankan Pengujian

```bash
python3 -m unittest discover -s tests -v
```
