<img src="assets/picasso-logo.png" width="112" height="112" alt="Picasso Image Viewer">

# Picasso Image Viewer

[Türkçe](#türkçe) · [English](#english)

**[Windows x64 için indir / Download for Windows x64 (MSI)](https://github.com/mustafakrkmz/Picasso-Image-Viewer/releases/latest/download/Picasso-Windows-x64.msi)**

## Türkçe

Kurulum dosyasına çift tıklayın. Ardından Başlat menüsünden **Picasso Image Viewer** uygulamasını açın.

Picasso, klasik Picasa Photo Viewer’dan esinlenen bir Windows fotoğraf görüntüleyicisidir. Bir fotoğrafı açtığınızda görüntü, masaüstünün üzerinde yarı saydam bir zeminle belirir. Fare tekerleğiyle ayrıntılara yaklaşabilir, ok tuşlarıyla aynı klasördeki diğer fotoğraflara geçebilirsiniz. Film şeridi dosyaları doğal sırada gösterir: `IMG_2.jpg`, `IMG_10.jpg` dosyasından önce gelir.

### Derleme ve ilk kullanım

Windows’ta Rust ve Cargo’nun güncel kararlı MSVC sürümünü kullanın. Derleme için Visual Studio Build Tools içindeki **C++ ile masaüstü geliştirme** iş yükü ve Windows SDK gerekir. Proje klasöründe PowerShell’i açıp çalıştırın:

```powershell
cargo build --release --locked
.\target\release\picasso.exe
```

**Ctrl+O** ile bir fotoğraf, **Ctrl+Shift+O** ile bir klasör seçin. Doğrudan komut satırından açmak için aşağıdaki örneklerde kendi dosya veya klasör yolunuzu kullanın:

```powershell
.\target\release\picasso.exe "C:\Fotograflar\IMG_2.jpg"
.\target\release\picasso.exe "C:\Fotograflar"
```

Dosya Gezgini’nden açmak için bir fotoğrafa sağ tıklayın ve **Birlikte aç → Başka bir uygulama seç** üzerinden `picasso.exe` dosyasını seçin.

### Fotoğraflara göz atma

- Yakınlaştırma imlecin bulunduğu noktayı korur. Yakınlaşınca görüntüyü sürükleyebilir veya sağ alttaki küçük haritaya tıklayarak başka bir bölgeye geçebilirsiniz.
- Fareyi alt kenara getirdiğinizde aynı klasördeki fotoğrafların film şeridi açılır. Komşu fotoğraflar arka planda yüklenir. Desteklenen dosyalarda tam görüntü hazırlanırken önce önizleme gösterilir.
- Bilgi panelinde görüntü boyutlarını ve dosyada bulunan EXIF kamera bilgilerini görebilirsiniz. Slayt gösterisi fotoğrafı üç saniyede bir değiştirir.

### Görüntü biçimleri

| Aile | Biçimler ve kapsam |
| --- | --- |
| Fotoğraf ve grafik | JPEG, PNG, TIFF, BMP, ICO, TGA, PNM ailesi, QOI, farbfeld, DDS, EXR ve HDR |
| Web ve vektör | GIF ve WebP (animasyon dahil), AVIF, JPEG XL, SVG ve sıkıştırılmış SVGZ |
| Windows codec desteği | HEIC, HEIF, HIF ve JPEG XR dosyalarını açmak için sistemde uyumlu bir Windows Imaging Component (WIC) codec’i gerekir. |
| Kamera RAW | DNG, Canon CR2/CR3, Nikon NEF/NRW, Sony ARW, Fujifilm RAF, Olympus ORF ve Panasonic RW2 dahil. Okunabilen görüntü ve gömülü önizleme kamera modeline göre değişebilir. |

Tanınan uzantıların tam listesi [src/formats.rs](src/formats.rs) dosyasındadır.

### Kısayollar

| İşlem | Kısayol |
| --- | --- |
| Önceki / sonraki fotoğraf | ← / → veya A / D |
| İlk / son fotoğraf | Home / End |
| Yakınlaştır / uzaklaştır | Fare tekerleği veya + / − |
| Görüntüyü kaydır | Sol fare tuşuyla sürükle |
| Pencereye sığdır / %100 arasında geçiş yap | Çift tık, orta fare tuşu veya 1 |
| Pencereye sığdır | F veya 0 |
| Sola / sağa döndür | Q / E |
| Yatay çevir | H |
| Film şeridini sabitle / serbest bırak | B |
| EXIF panelini aç / kapat | I |
| Slayt gösterisini başlat / durdur | S |
| GIF veya WebP animasyonunu oynat / duraklat | P |
| Saydam alanlarda dama desenini aç / kapat | T |
| Tam ekran | F11 veya Alt+Enter |
| Açık panelden ya da tam ekrandan çık, ardından pencere çerçevesini değiştir | Esc |
| Dosyayı Gezginde göster / klasörü yenile | Ctrl+E / F5 |
| Pencereyi kapat | Ctrl+W |

### Geliştirme

Picasso Rust ile yazılmıştır. Pencereyi Win32, arayüzü egui yönetir. Görüntü çözme kodu [src/decoder.rs](src/decoder.rs), arka planda yükleme ve önbellekleme kodu [src/engine.rs](src/engine.rs) içindedir.

Klasör sıralaması, dosya filtreleme, görüntü çözme ve küçük resim üretimi için birim testlerini çalıştırın:

```powershell
cargo test --locked
```

## English

Picasso is a Windows photo viewer inspired by the classic Picasa Photo Viewer. Open a photo and it appears over your desktop on a translucent background. Use the wheel to look closer or the arrow keys to browse the folder. The filmstrip sorts filenames naturally, so `IMG_2.jpg` comes before `IMG_10.jpg`.

### Install on Windows

Download the x64 installer using the link at the top of this page. Double-click the MSI, then open **Picasso Image Viewer** from the Start menu. Press **Ctrl+O** to open a photo or **Ctrl+Shift+O** to open a folder. To open photos from File Explorer, right-click a photo, choose **Open with → Choose another app**, and select `picasso.exe`.

### Browse photos

- Zoom with the mouse wheel to keep the detail under your pointer in view. Drag to pan, or click the small map in the lower-right corner to jump to another part of the photo.
- Move the pointer to the bottom edge to reveal the filmstrip. Picasso loads neighboring photos in the background and shows a preview first when the format supports it.
- Open the information panel to see the image dimensions and any available EXIF camera data. The slideshow advances every three seconds.

### Image formats

| Family | Formats and requirements |
| --- | --- |
| Photos and graphics | JPEG, PNG, TIFF, BMP, ICO, TGA, PNM family, QOI, farbfeld, DDS, EXR and HDR |
| Web and vector | GIF and WebP (including animation), AVIF, JPEG XL, SVG and compressed SVGZ |
| Windows codecs | HEIC, HEIF, HIF and JPEG XR require a compatible Windows Imaging Component (WIC) codec. |
| Camera RAW | Includes DNG, Canon CR2/CR3, Nikon NEF/NRW, Sony ARW, Fujifilm RAF, Olympus ORF and Panasonic RW2. Decoding and embedded preview availability depend on the camera model. |

See the [full list of recognized file extensions](src/formats.rs).

### Shortcuts

| Action | Shortcut |
| --- | --- |
| Previous / next photo | ← / → or A / D |
| First / last photo | Home / End |
| Zoom in / out | Mouse wheel or + / − |
| Pan | Left-click and drag |
| Switch between fit and 100% | Double-click, middle-click or 1 |
| Fit to window | F or 0 |
| Rotate left / right | Q / E |
| Flip horizontally | H |
| Pin / unpin the filmstrip | B |
| Toggle the EXIF panel | I |
| Start / stop the slideshow | S |
| Play / pause an animated GIF or WebP | P |
| Toggle the transparency checkerboard | T |
| Toggle full screen | F11 or Alt+Enter |
| Dismiss the panel, leave full screen, or toggle the window frame | Esc |
| Show the file in Explorer / refresh the folder | Ctrl+E / F5 |
| Close the window | Ctrl+W |

### Build from source

On Windows, install the stable Rust MSVC toolchain and Visual Studio Build Tools with **Desktop development with C++** and the Windows SDK. From the project directory, run:

```powershell
cargo build --release --locked
.\target\release\picasso.exe
```

To open a file or folder directly, pass its path as the first argument:

```powershell
.\target\release\picasso.exe "C:\Photos\IMG_2.jpg"
.\target\release\picasso.exe "C:\Photos"
```

Picasso uses Win32 for the window and egui for the interface. See [image decoding](src/decoder.rs) and [background loading and caching](src/engine.rs). Run `cargo test --locked` to check folder sorting, file filtering, decoding and thumbnail generation.
