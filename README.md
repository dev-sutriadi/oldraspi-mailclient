# Ruztpi Mail (`rmail`)

Klien email ringan untuk Raspberry Pi 1 / Zero (ARMv6, Alpine). Ditulis dengan Rust, memakai X11 tanpa GPU,
bergaya klasik, berbahasa Indonesia atau Inggris mengikuti `LANG`.

![Tampilan](docs/tampilan.png)

## Yang bisa dilakukan (0.3.0)

- Beberapa akun sekaligus: **Berkas > Tambah akun**, lalu klik nama akun di panel kiri untuk berpindah.
- Akun IMAP dan SMTP dengan TLS: port 993 dan 465 langsung terenkripsi, port lain memakai STARTTLS.
- Daftar folder dan pesan, lampiran bisa disimpan.
- Email HTML tampil dengan gaya yang tertanam di dalamnya (mesin `ruztpi-html` dari Ruztpi Browser): warna,
  huruf, tabel, gambar, dan tautan. Skrip tidak dijalankan dan CSS dari luar tidak dimuat.
- Gambar dari internet tidak dimuat sampai Anda menekan **Tampilkan gambar**, supaya pengirim tidak tahu
  emailnya dibuka. Alamat tautan terlihat di bilah status, dan peramban baru dibuka setelah Anda setuju.
- Tulis, balas, balas semua, teruskan, lampirkan berkas (batas 15 MB).
- Hapus ke folder Sampah, tandai belum dibaca, ambil surat otomatis tiap 5 menit.

Belum ada: kotak masuk gabungan, pemberitahuan surat baru dari akun yang tidak sedang dibuka, login OAuth (Outlook/Hotmail), pencarian, menyimpan konsep, baca tanpa jaringan.

## Akun

Isi saat pertama dibuka. Surat baru, balasan, dan terusan dikirim dari akun yang sedang dibuka. Pengaturannya disimpan di `~/.config/rmail/account` dengan izin hanya untuk pemiliknya.
Bila "Ingat kata sandi" dicentang, **kata sandi tersimpan apa adanya** di berkas itu.

Untuk Gmail, pakai `imap.gmail.com` / `smtp.gmail.com` dan "kata sandi aplikasi" (perlu verifikasi 2 langkah).
Server dengan sertifikat dari otoritas sendiri: set `RMAIL_CA_FILE=/lokasi/ca.pem`.

## Tombol

`F5` ambil surat, `Ctrl+N` tulis, `Ctrl+R` balas, `Ctrl+Shift+R` balas semua, `Ctrl+L` teruskan,
`Ctrl+T` teks biasa atau HTML,
`Ctrl+G` tampilkan gambar, `Spasi`/`PgUp`/`PgDn` gulir pesan, `Ctrl+Enter` kirim, `Del` hapus, `Ctrl+S` simpan lampiran, `Ctrl+Q` keluar.

## Build

```sh
cargo test --locked
sh armv6/build-armv6-musl.sh
```

Perlu font DejaVu (`apk add font-dejavu`). Tautan dibuka dengan `rbrowse`, atau `xdg-open` bila tidak ada.
Teks dalam tampilan HTML belum bisa dipilih: tekan `Ctrl+T` dulu untuk menyalin.
