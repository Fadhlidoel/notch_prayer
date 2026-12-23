# Notch Prayer

Widget *floating notch* ultra-ringan untuk **Windows 10/11** yang menampilkan jadwal salat dan pengingat azan secara **100% offline** sesuai kriteria **Kemenag RI**. Dibangun dengan **Tauri v2**, **Rust**, dan **Vanilla TypeScript**.

> Dokumentasi teknis lengkap tersedia di [arsitektur.md](./arsitektur.md).

---

## Tampilan di Windows

### Mode Expanded (Jadwal & Countdown)
![Tampilan Notch Prayer Mode Expanded di Windows 11](./docs/assets/notch-expanded-windows.jpg)

### Mode Collapsed (Idle / Indikator Pra-Azan)
![Tampilan Notch Prayer Mode Collapsed di Windows 11](./docs/assets/notch-collapsed-windows.jpg)

### Mode Alert (Waktu Azan)
![Tampilan Notch Prayer Mode Alert Azan di Windows 11](./docs/assets/notch-alert-windows.jpg)

---

## Highlight Utama

- **Ultra-ringan & Ringkas** — Binary release **4.65 MB**, installer **1.51 MB (NSIS)** / **2.20 MB (MSI)**, tanpa framework JavaScript berat dan tanpa file audio eksternal.
- **100% Offline & Privat** — Perhitungan jadwal salat lokal via crate [`salah`](https://crates.io/crates/salah) dengan kriteria resmi Kemenag RI (Fajr 20°, Isha 18°, Mazhab Shafi'i, ihtiyat +2m / Syuruq -2m), plus pemetaan 40 kota besar Indonesia secara offline (fallback `WIB`/`WITA`/`WIT`).
- **Native Win32 Click-Through** — Menggunakan `WS_EX_TOOLWINDOW`, `WS_EX_NOACTIVATE`, dan toggle dinamis `WS_EX_TRANSPARENT`. Tidak muncul di taskbar/Alt+Tab, tidak mencuri fokus, dan klik di mode *collapsed* selalu tembus ke jendela di belakangnya.
- **Event-Driven One-Shot Scheduler** — Tidak melakukan polling per detik. Aplikasi tidur pada satu `tokio::time::sleep` hingga waktu pengingat berikutnya, lalu otomatis menghitung ulang saat Windows bangun dari sleep/hibernate (`WM_POWERBROADCAST`) atau saat jam/zona waktu berubah (`WM_TIMECHANGE`).
- **Desain Tenang & Kontekstual** — Antarmuka monokrom matte (`#0d0d0d` / `#f5f5f5`) dengan satu aksen *butter yellow* (`#f6e27f`) yang hanya muncul saat mendekati waktu salat dan alert azan. Mendukung `prefers-reduced-motion` dan *tabular numerals*.
- **Audio Chime Sintetis** — Suara pengingat *two-tone* lembut ("Ting Ning") dibuat langsung lewat Web Audio API sehingga tidak membebani ukuran aplikasi.

---

## Fitur

- **3 Mode Notch:**
  - **Collapsed:** Garis tipis di tengah-atas layar (*click-through* aktif).
  - **Expanded:** Menampilkan lokasi & zona waktu, waktu salat berikutnya, countdown + progress bar, dan jadwal 5 waktu salat (Subuh, Dzuhur, Ashar, Maghrib, Isya).
  - **Alert (Pra-Azan & Azan):** Tetap terbuka sampai pengguna menekan **Tutup**, menekan `Escape`, atau mengarahkan kursor masuk lalu keluar dari panel alert.
- **Deteksi GPS One-Shot Otomatis:** Memanfaatkan Windows `Geolocator` API saat startup dan saat resume dari sleep, lalu langsung melepas handle sensor.
- **System Tray Minimal (5 Aksi):**
  1. Tampilkan / Sembunyikan Notch
  2. Atur Lokasi (membuka form pengaturan ringan)
  3. Test Notif Azan
  4. Suara Azan: Aktif / Mati
  5. Keluar
- **Persistensi Lokal Aman:** Konfigurasi disimpan secara atomik di `config.json` dalam `app_config_dir` dengan validasi nilai dan pemulihan otomatis ke default jika file hilang atau rusak.

---

## Persyaratan Sistem

- **OS:** Windows 10 / Windows 11 (x64)
- **WebView2 Runtime** (umumnya sudah terpasang di Windows 10/11)
- *(Opsional untuk deteksi otomatis)* Izin lokasi aktif di **Settings → Privacy & security → Location**

---

## Instalasi & Pengembangan

### Prasyarat Build
- [Node.js](https://nodejs.org/) & [pnpm](https://pnpm.io/)
- [Rust toolchain](https://rustup.rs/) (dengan Visual Studio Build Tools / MSVC C++)
- [Prasyarat Tauri v2 untuk Windows](https://v2.tauri.app/start/prerequisites/)

### Menjalankan Secara Lokal
```bash
pnpm install
pnpm tauri dev
```

### Build Frontend & Release Installer
```bash
# Build frontend (TypeScript check + Vite bundle)
pnpm build

# Build release binary + installer Windows (.exe NSIS & .msi)
pnpm tauri build
```

Hasil build akan tersedia di:
- `src-tauri/target/release/notch-prayer.exe`
- `src-tauri/target/release/bundle/nsis/Notch Prayer_0.1.0_x64-setup.exe`
- `src-tauri/target/release/bundle/msi/Notch Prayer_0.1.0_x64_en-US.msi`

### Menjalankan Pengujian
```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

---

## Struktur Project

```text
notch_prayer/
├── index.html                  # Markup 3 mode notch & form lokasi
├── docs/assets/                # Screenshot preview untuk README
├── src/
│   ├── main.ts                 # Controller UI, countdown, dan listener event
│   ├── styles.css              # Tema monokrom matte + aksen #F6E27F
│   ├── azanAudio.ts            # Synthesizer chime Web Audio API
│   ├── icons.ts                # 5 ikon SVG inline monokrom
│   ├── notchController.ts      # Wrapper IPC state & diagnostik jendela
│   ├── prayerTimes.ts          # Wrapper IPC jadwal salat & deteksi GPS
│   ├── prayerScheduler.ts      # Wrapper IPC scheduler & system events
│   └── appConfig.ts            # Wrapper IPC konfigurasi lokal
└── src-tauri/
    ├── Cargo.toml
    ├── tauri.conf.json         # Konfigurasi jendela notch, bundle, & CSP
    ├── src/
    │   ├── main.rs
    │   ├── lib.rs              # Setup Tauri & 15 IPC commands
    │   ├── window.rs           # Top-center & flag Win32
    │   ├── click_through.rs    # State machine & hover watcher DPI-aware
    │   ├── geolocation.rs      # Windows Geolocator one-shot & kota offline
    │   ├── prayer.rs           # Engine Kemenag RI & validator 5 waktu
    │   ├── scheduler.rs        # One-shot async scheduler (Tokio)
    │   ├── system_events.rs    # Listener WM_POWERBROADCAST / WM_TIMECHANGE
    │   ├── config.rs           # Store config.json atomik
    │   └── tray.rs             # Menu System Tray Windows
    └── tests/
        └── stage2_prayer_validation.rs
```

---

## Tech Stack

| Layer | Teknologi |
| :--- | :--- |
| Desktop Shell | [Tauri v2](https://v2.tauri.app/) |
| Backend | Rust (Edition 2024), Tokio |
| Native Windows API | `windows-sys` (`0.61`), `windows` (`0.62`) |
| Kalkulasi Waktu Salat | `salah` (`0.7`), `chrono` (`0.4`) |
| Frontend | Vanilla TypeScript (`~6.0`), Vite (`^8.0`), CSS |
| Audio | Web Audio API (tanpa aset eksternal) |

---

## Catatan

- Project ini saat ini dirancang dan diuji khusus untuk **Windows**.
- Metode perhitungan aktif saat ini adalah **Kemenag RI** (dengan dukungan offset menit per waktu salat di konfigurasi lokal).
