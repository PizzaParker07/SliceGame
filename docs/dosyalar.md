# Dosyalar

Ayarlar'daki üçüncü sekme. Servis tarafının kuralları `crates/slice-service/README.md`, "Dosyalar" başlığındadır.

| Parça | Dosya |
|---|---|
| Durum ve istekler | `slice-app/src/filepage.rs` |
| Çizim | `slice-app/src/filedraw.rs` |
| Düzenleyici: fare, tuş, kaydırma | `slice-app/src/editor.rs` |
| Metin: imleç, seçim, geri alma, arama | `slice-app/src/sheet.rs` |

- Kaydedilmemiş değişiklik varken başka dosya açılırsa, sunucu değişirse ya da pencere kapanırsa sorulur. Başka sekmeye geçince metin durur, sekmede sarı nokta görünür. Servis kapanıp açılırsa da kaybolmaz.
- Açık dosyaya beş saniyede bir bakılır. Diskte değiştiyse ve burada değişiklik yoksa yenisi gösterilir, varsa uyarılır.
- Satırı 20 000 bayttan uzun dosya açılmaz: satır her karede yeniden dizilir.
- Düzenleyicide yazı tipinin bitişik harfleri kapalıdır. GPUI, Geist Mono'nun `...` ve `!=` biçimlerini kaymış çiziyor.
- Mac'te getirilen dosyayı önce uygulama kopyalar: servisin İndirilenler'e izni yoktur.

Kısayollar (Mac'te Ctrl yerine Cmd): Ctrl+S kaydet, Ctrl+F bul, Ctrl+Z ve Ctrl+Shift+Z geri al ve yinele, Tab ve Shift+Tab girinti.

![Dosyalar](gorseller/dosyalar.jpg)
![Düzenleyici](gorseller/dosyalar-duzenleyici.jpg)
![Çöp](gorseller/dosyalar-cop.jpg)
![Rust](gorseller/dosyalar-rust.jpg)
