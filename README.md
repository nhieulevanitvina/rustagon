# 🦀 Rustagon

Môi trường phát triển PHP cục bộ cho **Windows**, viết bằng **Rust**: một ứng dụng thay thế Laragon, không có popup nhắc license, và hỗ trợ thêm **FrankenPHP**.

- Một file `rustagon.exe` (GUI + icon khay hệ thống) và `rgn.exe` (CLI)
- Portable giống Laragon: mọi thứ nằm trong `C:\Rustagon`, chép sang máy khác vẫn chạy
![Rustagon](assets/screenshot.png)

- Tải các thành phần **mới nhất từ nguồn chính thức** (windows.php.net, nginx.org, archive.mariadb.org, GitHub releases…)

## Tính năng (so với Laragon)

| Laragon | Rustagon |
|---|---|
| Start All / Stop All, icon khay hệ thống | ✔ (bấm X thì thu xuống khay) |
| Apache / Nginx | ✔ Apache (Apache Lounge) / Nginx, **+ FrankenPHP** (Caddy + PHP nhúng, có worker mode) |
| Chuyển phiên bản PHP | ✔ PHP 8.1 → 8.5 (NTS x64), cài nhiều bản song song |
| Bật/tắt extension PHP | ✔ Tick chọn ở tab PHP |
| MySQL / MariaDB | ✔ Tự khởi tạo dữ liệu, user `root` không mật khẩu (đổi được) |
| PostgreSQL, Redis | ✔ (bật ở Cài đặt) |
| Mail Catcher | ✔ Mailpit (`php.ini` tự trỏ SMTP về Mailpit) |
| Auto Virtual Hosts `*.test` | ✔ Mỗi thư mục trong `www\` → `<tên>.test`, tự nhận `public\` |
| SSL tự động | ✔ Root CA riêng + chứng chỉ chứa mọi domain, tự cấp lại khi thêm site |
| Sửa file `hosts` | ✔ Tự động (hỏi quyền Admin qua UAC khi cần) |
| Quick App | ✔ Laravel, **Laravel + Filament**, WordPress, Symfony, Blank (tự tạo DB + vhost) |
| Terminal có sẵn PATH | ✔ Windows Terminal/cmd với php, composer, node, mysql, git |
| Thêm vào PATH hệ thống | ✔ Qua `bin\shims` (php.cmd, composer.cmd…), tự trỏ theo phiên bản đang chọn |
| HeidiSQL | ✔ Tải ở tab Gói; nếu chưa có thì nút Database mở Adminer |
| Bộ cài `.exe` | ✔ NSIS: cài VC++ Runtime, tải bộ khởi đầu, PATH, shortcut, chạy cùng Windows |
| — | ✔ CLI `rgn`, catalog gói sửa được (`catalog.toml`) |

## Cài đặt

**Cách 1: dùng bộ cài.** Chạy `Rustagon-Setup-x.y.z.exe` (build theo hướng dẫn bên dưới, hoặc tải từ GitHub Releases nếu bạn đẩy repo lên GitHub). Bộ cài sẽ:
1. Cài vào `C:\Rustagon`
2. Cài Microsoft Visual C++ Redistributable (PHP và Apache bắt buộc phải có)
3. Tải sẵn PHP 8.4, Nginx, MariaDB 11.4, Composer, Adminer, Mailpit và CA bundle
4. Thêm `C:\Rustagon\bin\shims` vào PATH

**Cách 2: dùng bản portable.** Giải nén zip vào thư mục bất kỳ, chạy `rustagon.exe`, rồi bấm **"Tải bộ khởi đầu"**.

Lần đầu dùng HTTPS: vào **Cài đặt → 🔒 Cài Root CA vào Windows** và bấm *Yes*. Từ đó Chrome, Edge (và Firefox, khi `security.enterprise_roots.enabled` đang bật) sẽ tin các trang `https://*.test`.

## Build từ mã nguồn

### Trên Windows
```powershell
# Cài Rust (MSVC) từ https://rustup.rs, cùng Visual Studio Build Tools (C++)
winget install NSIS.NSIS        # nếu muốn đóng gói bộ cài
.\build.ps1                     # → dist\Rustagon-Setup-0.1.0.exe + dist\Rustagon-0.1.0-portable.zip
```

### Qua GitHub Actions (không cần cài gì)
Đẩy repo lên GitHub, workflow `.github/workflows/build.yml` sẽ build trên `windows-latest` và lưu bộ cài vào mục Artifacts. Khi push tag `v0.1.0`, nó tự tạo GitHub Release.

## Dùng hằng ngày

- **Tạo site:** tạo thư mục `C:\Rustagon\www\erp`, bấm **Reload**, rồi mở `https://erp.test`
- **Quick App:** vào tab Sites, chọn *Laravel + Filament*, nhập `erp`, bấm **Tạo**. Rustagon sẽ chạy composer, tạo database `erp`, sửa `.env`, chạy migrate và tạo vhost + SSL
- **Đổi PHP:** chọn phiên bản ở ô PHP, rồi bấm **Reload**
- **Đổi web server:** vào Cài đặt, chọn Nginx / Apache / FrankenPHP, bấm Lưu, rồi Start
- **Cấu hình riêng:** thêm vào `etc\nginx\custom\*.conf`, `etc\apache\custom\*.conf` hoặc `etc\frankenphp\custom\*.caddy` (các file sinh tự động sẽ bị ghi đè)

### CLI `rgn`
```text
rgn install php-8.3 frankenphp redis nodejs-lts heidisql git   # tải gói (xem: rgn list)
rgn use php php-8.3.29          # chọn phiên bản
rgn up                          # chạy mọi dịch vụ ở foreground (Ctrl+C để dừng)
rgn up web database             # chỉ chạy một số nhóm
rgn new filament erp            # Quick App từ dòng lệnh
rgn ext on redis                # bật extension
rgn status | rgn sync | rgn trust-ca | rgn path-add
```

## FrankenPHP

FrankenPHP chạy native trên Windows từ bản 1.12, và đã kèm sẵn PHP bên trong, nên không cần php-cgi. Rustagon sinh `etc\frankenphp\Caddyfile` với `php_server` cho từng site; `php.ini` nằm trong thư mục FrankenPHP (sửa ở tab PHP).

Muốn bật **worker mode** cho Laravel Octane hay Symfony Runtime, thêm khối site riêng vào `etc\frankenphp\custom\erp.caddy`, ví dụ:
```caddy
http://octane.test:80 {
	root * "C:/Rustagon/www/erp/public"
	php_server {
		worker "C:/Rustagon/www/erp/public/frankenphp-worker.php"
	}
}
```

## Nên cài/dùng thêm gì

1. **Microsoft Visual C++ Redistributable x64.** PHP (vs17) và Apache Lounge (VS18) bắt buộc phải có. Bộ cài đã tự cài; với bản portable thì tải tại https://aka.ms/vc14/vc_redist.x64.exe
2. **Thêm `C:\Rustagon` vào danh sách loại trừ của Windows Defender.** Composer, npm install và PHP nhanh hơn rất rõ (Laragon cũng khuyên làm vậy):
   `Add-MpPreference -ExclusionPath "C:\Rustagon"` (chạy PowerShell bằng quyền Admin)
3. **Git for Windows** (bản đầy đủ có Git Bash), hoặc gói MinGit trong tab Gói
4. **Node.js LTS** (tab Gói), cho Vite/Tailwind trong Laravel và Filament
5. **Windows Terminal.** Nút Terminal sẽ ưu tiên dùng nó
6. **HeidiSQL hoặc DBeaver** để quản lý database (HeidiSQL có trong tab Gói)
7. **Xdebug** khi cần debug: tải `php_xdebug.dll` đúng phiên bản (NTS, x64, vs17) từ xdebug.org/download, chép vào `bin\php\<bản>\ext\php_xdebug.dll`, rồi thêm `zend_extension=xdebug` và `xdebug.mode=debug` vào php.ini

## Cấu trúc thư mục

```text
C:\Rustagon\
  rustagon.exe  rgn.exe  rustagon.toml (cấu hình)  catalog.toml (danh mục gói)
  bin\php\php-8.4.x\  bin\nginx\nginx-1.x\  bin\mariadb\…  bin\shims\
  etc\nginx|apache|frankenphp|mariadb|ssl|apps\   ← sinh tự động
  www\                                           ← project của bạn
  data\mariadb|mysql|postgresql|redis|mailpit\   ← dữ liệu
  logs\  tmp\
```

## Giới hạn hiện tại

- Subdomain dạng `api.erp.test` đã có trong cấu hình web server và SSL, nhưng file `hosts` không hỗ trợ wildcard. Bạn cần tự thêm dòng `127.0.0.1 api.erp.test` (hoặc dùng Acrylic DNS).
- Chưa có tính năng chia sẻ site ra Internet (ngrok/cloudflared), chưa có Memcached/MongoDB, và chưa chọn được PHP riêng cho từng site.
- URL trong `catalog.toml` có thể lỗi thời theo thời gian (MySQL và PostgreSQL đang ghim phiên bản cụ thể). Nếu gói nào tải lỗi, hãy sửa URL trong file đó, không cần build lại.

Giấy phép MIT.
