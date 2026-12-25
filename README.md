# Ruztpi Mail (`rmail`)

Klien email ringan untuk Raspberry Pi 1 / Zero (ARMv6, Alpine). Ditulis dengan Rust, memakai X11 tanpa GPU,
bergaya klasik, berbahasa Indonesia atau Inggris mengikuti `LANG`.

![Tampilan](docs/tampilan.png)

## Yang bisa dilakukan (0.1.0)

- Akun IMAP dan SMTP dengan TLS: port 993 dan 465 langsung terenkripsi, port lain memakai STARTTLS.
- Daftar folder dan pesan, baca pesan (HTML ditampilkan sebagai teks), lampiran bisa disimpan.
- Tulis, balas, balas semua, teruskan, lampirkan berkas (batas 15 MB).
- Hapus ke folder Sampah, tandai belum dibaca, ambil surat otomatis tiap 5 menit.

Belum ada: beberapa akun sekaligus, login OAuth (Outlook/Hotmail), pencarian, menyimpan konsep, baca tanpa jaringan.

## Akun

Isi saat pertama dibuka. Pengaturannya disimpan di `~/.config/rmail/account` dengan izin hanya untuk pemiliknya.
Bila "Ingat kata sandi" dicentang, **kata sandi tersimpan apa adanya** di berkas itu.

Untuk Gmail, pakai `imap.gmail.com` / `smtp.gmail.com` dan "kata sandi aplikasi" (perlu verifikasi 2 langkah).
Server dengan sertifikat dari otoritas sendiri: set `RMAIL_CA_FILE=/lokasi/ca.pem`.

## Tombol

`F5` ambil surat, `Ctrl+N` tulis, `Ctrl+R` balas, `Ctrl+Shift+R` balas semua, `Ctrl+L` teruskan,
`Ctrl+Enter` kirim, `Del` hapus, `Ctrl+S` simpan lampiran, `Ctrl+Q` keluar.

## Build

```sh
cargo test --locked
sh armv6/build-armv6-musl.sh
```

Perlu font DejaVu (`apk add font-dejavu`).
