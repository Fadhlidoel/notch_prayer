# Arsitektur Notch Prayer

Dokumen ini menjelaskan arsitektur teknis **Notch Prayer**, aplikasi desktop Windows berbasis **Tauri v2**, **Rust**, dan **Vanilla TypeScript** yang berfungsi sebagai *floating notch* pengingat waktu salat offline sesuai kriteria **Kemenag RI**.

---

## 1. Tujuan & Prinsip Desain

- **Offline-first & Privat:** Perhitungan jadwal salat, resolusi zona waktu Indonesia (`WIB`/`WITA`/`WIT`), dan pemetaan nama kota berjalan 100% lokal tanpa API pihak ketiga.
- **Ringan di Idle:** Tidak ada polling jadwal per detik maupun loop animasi/blur berat. Countdown hanya aktif saat panel `expanded` dibuka, deteksi GPS dijalankan secara *one-shot*, dan scheduler tidur pada satu `tokio::time::sleep`.
- **Tidak Mengganggu Alur Kerja:** Jendela notch menggunakan flag Win32 `WS_EX_TOOLWINDOW` dan `WS_EX_NOACTIVATE` (tidak muncul di taskbar/Alt+Tab, tidak mencuri fokus), serta *click-through* otomatis saat mode `collapsed`.
- **Minimalis Tanpa Framework Frontend:** UI ditulis dengan TypeScript murni, CSS murni, dan 5 ikon SVG inline; audio notifikasi disintesis langsung lewat Web Audio API.

---

## 2. Gambaran Sistem

```mermaid
flowchart TB
    subgraph Windows["Windows OS (Win32 / WinRT)"]
        GPS["Windows Geolocator API\n(One-Shot)"]
        Events["WM_POWERBROADCAST &\nWM_TIMECHANGE"]
        Cursor["GetCursorPos &\nGWL_EXSTYLE"]
        TrayOS["Windows System Tray"]
    end

    subgraph Rust["Backend Rust (Tauri v2)"]
        Lib["lib.rs\n(App Setup & 15 Commands)"]
        Win["window.rs\n(Top-Center & Win32 Flags)"]
        CT["click_through.rs\n(State Machine & Hover Watcher)"]
        Geo["geolocation.rs\n(One-Shot GPS & Offline City Snap)"]
        Prayer["prayer.rs\n(Kemenag RI Engine & Validator)"]
        Sched["scheduler.rs\n(One-Shot Async Scheduler)"]
        SysEv["system_events.rs\n(Hidden Broadcast Window)"]
        Cfg["config.rs\n(Atomic config.json)"]
        Tray["tray.rs\n(5 Real Tray Actions)"]
    end

    subgraph Web["Frontend WebView (Vanilla TS)"]
        Main["main.ts\n(3-Mode UI Controller)"]
        Audio["azanAudio.ts\n(Web Audio Chime)"]
        Wrap["IPC Wrappers\n(notchController, prayerTimes,\nprayerScheduler, appConfig)"]
        CSS["styles.css\n(Monochrome + #F6E27F)"]
    end

    GPS --> Geo --> Prayer
    Events --> SysEv --> Sched
    Cursor <--> CT
    CT --> Win
    TrayOS <--> Tray

    Lib --> Win
    Lib --> CT
    Lib --> Geo
    Lib --> Prayer
    Lib --> Sched
    Lib --> SysEv
    Lib --> Cfg
    Lib --> Tray

    Sched -->|"prayer:reminder-triggered"| Wrap
    Sched -->|"prayer:scheduler-recalculated"| Wrap
    CT -->|"notch:interaction-changed"| Wrap
    Prayer -->|"prayer:schedule-updated"| Wrap
    Cfg -->|"config:updated"| Wrap
    Tray -->|"tray:open-settings"| Wrap

    Wrap <-->|"invoke() commands"| Lib
    Wrap --> Main
    Main --> Audio
    Main --> CSS
```

---

## 3. Struktur Modul

### Backend (`src-tauri/src/`)
| Modul | Tanggung Jawab Utama |
| :--- | :--- |
| `main.rs` | Entry point aplikasi Windows (`windows_subsystem = "windows"` di release) yang memanggil `notch_prayer_lib::run()`. |
| `lib.rs` | Orkestrasi startup, registrasi state (`Arc<Mutex<...>>`), one-shot GPS startup/resume, dan 15 `tauri::command`. |
| `window.rs` | Penempatan jendela *top-center* monitor utama, penerapan `WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE` (menghapus `WS_EX_APPWINDOW`, set `HWND_TOPMOST`), serta diagnostik jendela. |
| `click_through.rs` | State machine 3 mode (`Collapsed`, `Expanded`, `Alert`), toggle `WS_EX_TRANSPARENT` + `WS_EX_LAYERED`, dan thread hover watcher DPI-aware (interval 80 ms, melewati query geometri jika kursor diam). |
| `geolocation.rs` | Query *one-shot* ke `windows::Devices::Geolocation::Geolocator` (max age 5 menit, timeout 8 detik) dan snap koordinat ke 40 kota besar Indonesia via jarak Haversine (radius ≤ 75 km; fallback `GPS (WIB/WITA/WIT)`). |
| `prayer.rs` | Validasi sumber GPS (`LocationSource::Gps` saja, batas koordinat, tolak `(0, 0)`, akurasi ≤ 5.000 m), resolusi zona waktu Indonesia, perhitungan Kemenag RI via `salah` (`Fajr 20°`, `Isha 18°`, `Madhab::Shafi`, ihtiyat `+2m` / Syuruq `-2m`), dan validasi urutan kronologis 5 waktu salat (+ Syuruq) dengan jarak minimal 15 menit. |
| `scheduler.rs` | One-shot async scheduler (`tokio::time::sleep` + `Notify`). Memilih target `PreAzan` atau `Azan` terdekat, rollover otomatis ke hari berikutnya setelah Isya, dan rekalkulasi saat menerima event sistem. |
| `system_events.rs` | Hidden top-level Win32 window (bukan `HWND_MESSAGE` agar menerima broadcast) untuk menangkap `WM_POWERBROADCAST` (`PowerResume`) dan `WM_TIMECHANGE` (`TimeOrTimezoneChanged`). |
| `config.rs` | Persistensi `config.json` di `app_config_dir` dengan validasi nilai, penulisan atomik (`.json.tmp` lalu rename), dan fallback aman ke default (Jakarta, Kemenag RI, pra-azan 10 menit, suara aktif). |
| `tray.rs` | System Tray dengan 5 aksi nyata: *Tampilkan/Sembunyikan Notch*, *Atur Lokasi* (expanded pinned), *Test Notif Azan*, *Suara Azan: Aktif/Mati*, dan *Keluar*. |

### Frontend (`src/`)
| Modul | Tanggung Jawab Utama |
| :--- | :--- |
| `index.html` | Struktur semantik 3 tampilan (`#view-expanded`, `#view-alert`, `#view-settings`) + `#notch-pill`. |
| `main.ts` | Controller UI, render jadwal & progress bar, countdown per detik hanya saat mode `expanded` terbuka, shortcut `Escape`, dan penanganan event dari Rust. |
| `azanAudio.ts` | Synthesizer *two-tone chime* ("Ting Ning", E5 `659.25 Hz` & C5 `523.25 Hz` + harmonik 2×) berbasis Web Audio API; melepaskan resource segera setelah selesai/dihentikan. |
| `icons.ts` | 5 ikon SVG inline monokrom 16×16 (`clock`, `location`, `bell`, `bellOff`, `check`). |
| `styles.css` | Palet monokrom matte (`#0d0d0d`, `#f5f5f5`, border `#262626`) dengan 1 aksen *butter yellow* (`#f6e27f`), tabular numerals, dan `prefers-reduced-motion`. |
| `notchController.ts` | Typed wrapper IPC untuk mode notch, click-through, dan diagnostik jendela. |
| `prayerTimes.ts` | Typed wrapper IPC untuk kalkulasi/update jadwal salat dan deteksi GPS. |
| `prayerScheduler.ts` | Typed wrapper IPC untuk target salat berikutnya, reschedule, dan event scheduler. |
| `appConfig.ts` | Typed wrapper IPC untuk baca, simpan, reset, dan listener perubahan `config.json`. |

---

## 4. State Machine & Interaksi Click-Through

```mermaid
stateDiagram-v2
    [*] --> Collapsed: Startup (click-through = ON)
    Collapsed --> Expanded: Kursor masuk strip atas\n(156×16 logical px)
    Expanded --> Collapsed: Kursor keluar panel\n(344×196 logical px)\n[jika tidak pinned]
    Expanded --> Collapsed: Klik "Tutup" / Escape
    Collapsed --> Alert: prayer:reminder-triggered\natau Tray "Test Notif Azan"
    Expanded --> Alert: prayer:reminder-triggered
    Alert --> Alert: Kursor masuk panel\n(alert_cursor_entered = true)
    Alert --> Collapsed: Kursor keluar setelah masuk\n(stop audio)
    Alert --> Collapsed: Klik "Tutup" / Escape\n(stop audio)
```

Aturan inti di `click_through.rs`:
- `click_through = true` **hanya** saat `mode == Collapsed` dan kursor berada di luar zona hover.
- Saat `Expanded` dibuka dari System Tray (*Atur Lokasi*), flag `pinned_open = true` menjaga panel tetap terbuka walaupun kursor masih berada di area taskbar.
- Saat user menutup panel secara eksplisit sementara kursor masih di strip atas, `require_leave_before_reopen = true` mencegah panel langsung terbuka ulang.

---

## 5. Kontrak IPC (Tauri Commands & Events)

### Commands (Frontend → Backend)
| Kategori | Command | Fungsi |
| :--- | :--- | :--- |
| Window | `get_window_diagnostics` | Membaca posisi, ukuran, DPI, dan flag Win32 jendela. |
| Window | `reposition_notch_top_center` | Memindahkan jendela kembali ke *top-center* monitor utama. |
| Interaction | `get_notch_state` | Mengambil snapshot `{ mode, hovering_notch_zone, click_through_active }`. |
| Interaction | `set_notch_mode` | Mengubah mode (`collapsed` / `expanded` / `alert`) dan menerapkan click-through. |
| Interaction | `set_click_through` | Override manual status click-through untuk diagnostik. |
| Prayer & GPS | `get_prayer_times` | Menghitung jadwal salat tervalidasi tanpa memodifikasi state aktif. |
| Prayer & GPS | `update_prayer_schedule` | Memvalidasi & menyimpan jadwal GPS baru lalu reschedule timer. |
| Prayer & GPS | `get_active_prayer_schedule` | Mengambil jadwal aktif yang tersimpan di memori. |
| Prayer & GPS | `detect_and_apply_gps_location` | Menjalankan deteksi GPS Windows *one-shot* lalu memperbarui config, jadwal, dan timer. |
| Config | `get_app_config` | Membaca konfigurasi aktif dari `ConfigStore`. |
| Config | `save_app_config` | Validasi & simpan atomik ke `config.json`, lalu reschedule timer. |
| Config | `reset_app_config` | Mengembalikan konfigurasi ke default Jakarta. |
| Scheduler | `get_next_prayer_target` | Mengambil target pengingat berikutnya dan sisa detik. |
| Scheduler | `reschedule_prayer_timer` | Memicu perhitungan ulang target timer dari jadwal & config aktif. |
| System Events | `handle_system_wake_or_time_change` | Menangani simulasi/event resume atau perubahan waktu sistem. |

### Events (Backend → Frontend)
| Event | Pemicu | Efek di UI |
| :--- | :--- | :--- |
| `notch:interaction-changed` | Hover watcher, command mode, atau tray | Transisi mode panel & hentikan audio jika alert ditutup via hover-leave. |
| `prayer:schedule-updated` | Update GPS, rollover tanggal, atau wake | Perbarui jadwal 5 waktu salat dan label kota/zona. |
| `prayer:scheduler-recalculated` | Event wake atau perubahan jam sistem | Perbarui target berikutnya & indikator `data-approaching`. |
| `prayer:reminder-triggered` | One-shot timer atau tray *Test Notif Azan* | Putar chime (jika suara aktif) dan masuk ke mode `alert`. |
| `config:updated` | Save/reset config atau toggle suara tray | Sinkronisasi status tombol suara dan konfigurasi lokal. |
| `tray:open-settings` | Menu tray *Atur Lokasi* | Buka form `#view-settings` dalam mode expanded pinned. |

---

## 6. Alur One-Shot Scheduler & Pemulihan Sistem

```mermaid
sequenceDiagram
    participant OS as Windows OS
    participant Ev as system_events.rs
    participant Sch as PrayerScheduler
    participant GPS as geolocation.rs
    participant UI as Frontend (main.ts)

    Sch->>Sch: Hitung target berikutnya (PreAzan / Azan)
    Sch->>Sch: tokio::time::sleep(delay)
    Note over Sch: 0% polling selama menunggu

    alt Target tercapai
        Sch-->>UI: emit("prayer:reminder-triggered")
        UI->>UI: Chime Web Audio + Mode Alert
        Sch->>Sch: Rollover jika lewat Isya & arm target berikutnya
    else Sleep Resume / Ganti Waktu
        OS->>Ev: WM_POWERBROADCAST / WM_TIMECHANGE
        Ev->>Sch: handle_system_event(reason, Utc::now())
        Sch->>Sch: Recompute today/tomorrow jika tanggal bergeser
        Sch-->>UI: emit("prayer:scheduler-recalculated")
        opt Khusus PowerResume
            Ev->>GPS: spawn_one_shot_auto_gps()
        end
    end
```

---

## 7. Keamanan & Optimasi Build

- **CSP Ketat:** Diatur di `src-tauri/tauri.conf.json`:
  `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src ipc: http://ipc.localhost`
- **Validasi Input:** `config.rs` memvalidasi panjang nama kota (≤ 120 karakter), rentang koordinat, penolakan `(0, 0)`, offset menit (`[-60, 60]`), dan pengingat pra-azan (`[0, 60]`).
- **Profil Release (`src-tauri/Cargo.toml`):** `codegen-units = 1`, `lto = true`, `opt-level = 3`, `panic = "abort"`, `strip = true`.
- **Ukuran Artefak Release (Windows x64):**
  - `notch-prayer.exe`: **4.65 MB**
  - NSIS Installer (`setup.exe`): **1.51 MB**
  - MSI Installer (`.msi`): **2.20 MB**

---

## 8. Strategi Pengujian

- **Unit test di setiap modul Rust:**
  - `window.rs`: kalkulasi *top-center* lintas resolusi/multi-monitor & manipulasi bit Win32 (`WS_EX_TOOLWINDOW`, `WS_EX_NOACTIVATE`, `WS_EX_TRANSPARENT`, `WS_EX_LAYERED`).
  - `click_through.rs`: state machine hover, pinned settings, alert enter-then-leave, dan hit-test DPI 100%/125%/150% + origin negatif/positif.
  - `prayer.rs`: akurasi Kemenag RI (Jakarta, Makassar, Jayapura), penolakan sumber non-GPS, validasi offset zona waktu, dan urutan kronologis 5 waktu salat.
  - `geolocation.rs`: pencocokan offline kota Indonesia & fallback zona `GPS (WIB/WITA/WIT)`.
  - `config.rs`: inisialisasi default, persistensi lintas restart, pemulihan file korup, dan penolakan nilai tidak valid.
  - `scheduler.rs`: urutan Pre-Azan → Azan → rollover Subuh esok hari, ketepatan *one-shot*, pembatalan reschedule, dan resume lintas tengah malam.
  - `system_events.rs`: klasifikasi `WM_POWERBROADCAST` dan `WM_TIMECHANGE`.
  - `tray.rs`: pemetaan aksi menu tray, label toggle suara, dan payload *Test Notif Azan*.
  - `lib.rs`: verifikasi flag jendela *floating notch* di `tauri.conf.json`.
- **Integration test (`src-tauri/tests/stage2_prayer_validation.rs`):** matriks regional WIB/WITA/WIT lintas musim, akurasi ekuinoks ±3 menit, progresi penuh 1 hari tanpa melewatkan salat, transisi tengah malam, offset menit, serta simulasi `TimeOrTimezoneChanged`.
