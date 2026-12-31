# Eklentiler: plan

Türler `slice-proto` içinde: `Plugin`, `FoundPlugin`, `PluginOffer`.

## Kullanıcı ne yapar?

1. **Kurulu olanları görür.** Uygulama simgesi gibi dizilir; kapalı olan soluktur (taslak: `taslaklar/A-minecraft/eklenti.jpg`).
2. **Arar ve kurar.** Modrinth'te, sunucunun sürümüne uyanlar arasında. Boş aramada en çok indirilenler gelir.
3. **Açar, kapatır, günceller, siler.** Değişiklik sunucu yeniden başlayınca geçerli olur; ekran bunu açıkça söyler ve tek düğmeyle yeniden başlatır.

## Kurallar

- Eklenti sunucuda her şeyi yapabilen koddur. Kurmadan önce adı, geliştiricisi, indirilme sayısı ve kaynağı gösterilir; kurulumu her zaman kullanıcı başlatır.
- Yalnızca Modrinth'in kendi adreslerinden iner, SHA-512 özeti tutmazsa dosya silinir. Kararlı (`release`) sürüm seçilir; yoksa `beta` olduğu söylenir.
- Zorunlu bağımlılıklar listelenir ve kullanıcı onaylarsa birlikte kurulur.
- Kapatmak dosyayı silmez, adını `.jar.kapali` yapar. Silmek ayar klasörüne dokunmaz.
- Kullanıcının elle koyduğu jar'lar da listelenir (`plugin.yml` ya da `paper-plugin.yml` okunur) ve izinsiz değiştirilmez.
- Güncelleme ve silme, önce yedek alır. Sunucu açıkken de yapılabilir; dosya kilitliyse (Windows) kapatınca uygulanır.
- Aramalar servisten yapılır. Modrinth'e sunucu, oyuncu ya da kullanıcı bilgisi gönderilmez. Elle konanlar dahil jar'ların yalnızca SHA-512 özeti gider; dosyayı tanımanın yolu budur.
- Gerçek Paper 26.3'te denendi: Chunky ve ViaRewind (gerektirdikleriyle) kuruldu, yüklendi, kapatıldı, silindi. Windows'ta denenmedi.

## Sonraki adım: Zararlar

"Evi kim yıktı?" ekranı blok kaydı tutan bir eklentiye dayanır. Eklenti kurma çalışınca hazır bir kayıt eklentisine bağlanmak ile kendi küçük eklentimizi yazmak karşılaştırılır.

## Modrinth'te olmayanlar ve CurseForge

CurseForge'un API'si geliştiriciye özel, paylaşılması yasak bir anahtar ister ([koşullar](https://support.curseforge.com/support/solutions/articles/9000207405)); uygulamanın içine konan anahtar herkese açılmış olur. Dosyaları doğrudan indirmek de anahtar ister. Bu yüzden API kullanılmaz ve site taranmaz:

1. "CurseForge'da ara" sitenin kendi sayfasını uygulamanın içinde, sunucunun sürümü ve yükleyicisiyle açar (ayrıntı: `rust.md`, "Mağazalar"). Linux'ta ve WebView2'si olmayan Windows'ta kullanıcının tarayıcısında açılır. İndirmeyi kullanıcı yapar.
2. Uygulama yarım saat boyunca İndirilenler klasörüne yeni gelen `.jar` dosyalarına bakar (`bring.rs`). Boyu iki bakışta değişmeyen dosya inmiş sayılır.
3. Dosya `<veri>/gelen/` altına kopyalanır, çünkü Mac İndirilenler'i yalnızca izin verilen programa açar. Servis kopyayı okur (`Ask::ReadPlugin`), kullanıcı onaylarsa ekler (`Ask::AddPlugin`, `plugfile.rs`).

"Dosyadan ekle" aynı yolu elle seçilen dosyayla kullanır. Başka yükleyicinin modu ve yalnız oyuncuda çalışan Fabric modu nedeni söylenerek geri çevrilir. Aynı adla kendini tanıtan eski dosyanın yerine geçilir, önce yedek alınır.

İleride API istenirse: CurseForge'dan onaylı anahtar ve onu saklayan bir aracı sunucu gerekir.
