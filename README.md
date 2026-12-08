# Picasso

**[Windows x64 için indir (MSI)](https://github.com/mustafakrkmz/Picasso-Image-Viewer/releases/download/v0.1.0/Picasso-0.1.0-Windows-x64.msi)**

Kurulum dosyasına çift tıklayın. Ardından Başlat menüsünden **Picasso Image Viewer** uygulamasını açın.

Picasso, klasik Picasa Photo Viewer’dan esinlenen bir Windows fotoğraf görüntüleyicisidir. Bir fotoğrafı açtığınızda görüntü, masaüstünün üzerinde yarı saydam bir zeminle belirir. Fare tekerleğiyle ayrıntılara yaklaşabilir, ok tuşlarıyla aynı klasördeki diğer fotoğraflara geçebilirsiniz. Film şeridi dosyaları doğal sırada gösterir: `IMG_2.jpg`, `IMG_10.jpg` dosyasından önce gelir.

## Derleme ve ilk kullanım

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

## Fotoğraflara göz atma

- Yakınlaştırma imlecin bulunduğu noktayı korur. Yakınlaşınca görüntüyü sürükleyebilir veya sağ alttaki küçük haritaya tıklayarak başka bir bölgeye geçebilirsiniz.
- Fareyi alt kenara getirdiğinizde aynı klasördeki fotoğrafların film şeridi açılır. Komşu fotoğraflar arka planda yüklenir. Desteklenen dosyalarda tam görüntü hazırlanırken önce önizleme gösterilir.
- Bilgi panelinde görüntü boyutlarını ve dosyada bulunan EXIF kamera bilgilerini görebilirsiniz. Slayt gösterisi fotoğrafı üç saniyede bir değiştirir.

## Görüntü biçimleri

| Aile | Biçimler ve kapsam |
| --- | --- |
| Fotoğraf ve grafik | JPEG, PNG, TIFF, BMP, ICO, TGA, PNM ailesi, QOI, farbfeld, DDS, EXR ve HDR |
| Web ve vektör | GIF ve WebP (animasyon dahil), AVIF, JPEG XL, SVG ve sıkıştırılmış SVGZ |
| Windows codec desteği | HEIC, HEIF, HIF ve JPEG XR dosyalarını açmak için sistemde uyumlu bir Windows Imaging Component (WIC) codec’i gerekir. |
| Kamera RAW | DNG, Canon CR2/CR3, Nikon NEF/NRW, Sony ARW, Fujifilm RAF, Olympus ORF ve Panasonic RW2 dahil. Okunabilen görüntü ve gömülü önizleme kamera modeline göre değişebilir. |

Tanınan uzantıların tam listesi [src/formats.rs](src/formats.rs) dosyasındadır.

## Kısayollar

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

## Geliştirme

Picasso Rust ile yazılmıştır. Pencereyi Win32, arayüzü egui yönetir. Görüntü çözme kodu [src/decoder.rs](src/decoder.rs), arka planda yükleme ve önbellekleme kodu [src/engine.rs](src/engine.rs) içindedir.

Klasör sıralaması, dosya filtreleme, görüntü çözme ve küçük resim üretimi için birim testlerini çalıştırın:

```powershell
cargo test --locked
```
