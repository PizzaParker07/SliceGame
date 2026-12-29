# slice-service

SliceGame'in arka plan servisi. Paper sunucusu kurar, çalıştırır, izler ve arayüze `slice-proto` ile anlatır. Sözleşme: [`docs/mimari.md`](../../docs/mimari.md).

## Çalıştırma

```bash
cargo run -p slice-service
```

Başka bir veri klasörüyle denemek için `SLICEGAME_HOME` ayarlayın. Servis boş bir port seçer, `service.json` dosyasına yazar ve `ws://127.0.0.1:<port>/v1` adresini dinler. İlk ileti `Hello` ve `token` dosyasının içeriğidir.

Ctrl+C ya da SIGTERM gelince önce açık sunucuları `stop` ile kapatır, sonra çıkar. Aynı veri klasöründe ikinci bir servis açılmaz.

```
<veri klasörü>/
  token, service.json, service.lock
  java/<ana sürüm>/              Adoptium'dan indirilen Java
  servers/<id>/
    slice.json                   kayıt
    slice-calisan.json           süreç açıkken numarası
    server.jar, server.properties, eula.txt, ...
```

## Davranış

- **Sürüm:** Sürüm istenmezse `STABLE` yapısı olan en yeni Paper kurulur; bu, Minecraft'ın en yeni sürümünden geride olabilir. Sürüm açıkça istenir ve kararlı yapısı yoksa en yeni deneme yapısı kurulur, konsola uyarı düşer.
- **Java:** Ana sürüm Mojang'ın sürüm bilgisinden okunur ve birebir aranır: önce `java/`, sonra `JAVA_HOME` ve `PATH`, yoksa indirilir.
- **EULA:** `eula.txt` yalnızca `AcceptEula` ile yazılır.
- **Kurulum hatası:** Sözleşmede ayrı bir durum olmadığı için `Crashed` olur. `Start` kurulumu baştan dener.
- **Bellek:** `memory_mb`, Java yığınının sınırıdır (`-Xmx`). Süreç toplamda bundan biraz fazlasını kullanır.
- **Oyuncular:** Konum, dünya ve can 2 saniyede bir, kalanı 10 saniyede bir okunur. Bağlı arayüz yokken sorulmaz.
- **Envanter yuvaları:** 0–35 çanta, 100–103 zırh (ayak, bacak, gövde, baş), -106 ikinci el.
- **Servis çökerse** oyun sunucusu arkada açık kalır. Yeni servis bunu `Crashed` olarak bildirir. `Start` eski süreci kapatıp yenisini açar, `Stop` yalnızca kapatır.

## Testler

```bash
cargo test -p slice-service
```

Uçtan uca testler gerçek Minecraft çalıştırmaz. `examples/fake_paper.rs` Paper'ın konsol biçimini taklit eder, indirmeler yerel bir sunucudan gelir.

Gerçek Paper denemesi ayrıdır ve elle çalıştırılır. İnternetten indirir ve Minecraft EULA'sını (https://aka.ms/MinecraftEULA) sizin onaylamanızı ister:

```bash
SLICE_EULA_ONAY=evet cargo test -p slice-service --test gercek_paper -- --ignored --nocapture
```

## Bilinen eksikler

- **Gerçek Paper'da oyuncu bağlıyken denenmedi.** Paper 26.3 ile kurulum, başlatma, konsol, TPS ve durdurma denendi. Oyuncu girişi, konumu ve envanteri yalnızca sahte sunucuya göre doğrulandı. `gercek_paper` testinin kendisi henüz koşturulmadı.
- **Windows'ta çalıştırılmadı,** yalnızca derlemesi ve clippy'si denetlendi. Windows'ta arkada açık kalan süreç dünya kaydedilmeden kapatılır.
- Sorduğumuz komutlar arayüzün konsolunda görünmez ama Paper'ın kendi `logs/latest.log` dosyasına yazılır.
- Adı `[A-Za-z0-9_]{1,16}` dışında olan oyuncular (örneğin Geyser'ın `.Ad` biçimi) listeye girmez.
- Eklentilerin açtığı ek dünyalarda konum `None` kalır. Sohbet biçimini değiştiren eklentilerde sohbet satırı `Info` görünür.
- Konsol geçmişi bellektedir (son 2000 satır), servis kapanınca silinir.
- Sunucu silme, ayar değiştirme, Paper güncelleme ve kurulumu iptal etme yok; sözleşmede de yok.
- Harita karoları `Authorization: Bearer <token>` ister, şimdilik 404 döner. Bağlamak için `TileSource` uygulanıp `main.rs`'teki `NoTiles` yerine verilir, değişen karo `Service::publish` ile duyurulur.
- macOS'ta Java indirilmez.
