# Iqra Digital Mushaf (Jilid 1–6) — Rust Edition (Axum + Tera + Full HTMX)

Aplikasi web pembelajaran membaca Al-Qur'an metode **Iqra (Jilid 1–6)** berbasis **Digital Mushaf** yang ditulis dalam **Rust** (`Axum 0.7`, `Tera`, `Rusqlite`, `Reqwest`) dengan arsitektur **Full HTMX**, dukungan PWA, audio pelafalan gaya Indonesia, histori belajar, dan opsional login Google OAuth 2.0.

> Versi awal berbasis Python-Flask tersedia pada branch `python-flask`.

## Fitur Utama

- **Kurikulum Lengkap Jilid 1–6 (182 Halaman)** + **Panduan Makhraj Dasar (28 Huruf)** dengan tata letak RTL (`dir="rtl"`) dan font `Scheherazade New` + `Plus Jakarta Sans` terbundel lokal.
- **Full HTMX Interactivity**: navigasi halaman, Page Grid Drawer, Panel Pengaturan, Mode Santri (Audio) vs Mode Ustadz (Simak / Tandai Blok), tema *Warm Paper Cream* & *Dark Mode*, 4 skala ukuran huruf Arab, dan mode layar penuh kelas.
- **Audio Pelafalan Gaya Indonesia**: format fonetik Iqra Indonesia (`id-ID` default) dan pilihan Qari Arab (`ar-SA`), dengan cache MP3 lokal otomatis.
- **Histori Belajar & Penghormatan Penyusun**: modal sejarah & penghormatan untuk Alm. K.H. As'ad Humam & Team Tadarus AMM Yogyakarta saat kunjungan pertama, serta timeline histori belajar langsung di beranda dan `/histori`.
- **Opsional Google OAuth 2.0**: mendukung penggabungan progres mode tamu ke akun Gmail melalui `client_secret_*.json` atau `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET`.
- **Hardened HTTP Security Headers**: `Content-Security-Policy` (`script-src 'self'` tanpa `unsafe-inline`), `X-Frame-Options: SAMEORIGIN`, `Referrer-Policy`, `Permissions-Policy`, `X-Content-Type-Options: nosniff`, dan `Strict-Transport-Security`.

## Menjalankan Secara Lokal

```bash
PORT=9090 cargo run --release
```

## Pengujian

```bash
cargo test
```

## Cross-Compile ARMv7

```bash
CC_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-gcc \
AR_armv7_unknown_linux_gnueabihf=arm-linux-gnueabihf-ar \
cargo build --release --target armv7-unknown-linux-gnueabihf
```
