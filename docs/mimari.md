# Mimari

```
slice-app (GPUI arayüzü)  ⇄  slice-service (arka plan servisi)  →  oyun sunucusu süreci
                 slice-proto                 └ slice-mcmap (dünya dosyası → harita karosu)
```

| Crate | Görevi | Bilmediği |
|---|---|---|
| `slice-proto` | İki tarafın ortak türleri | Ağ, dosya, arayüz |
| `slice-service` | Kurar, başlatır, izler, API sunar | Arayüz |
| `slice-mcmap` | Minecraft dünya dosyasından karo çizer | Ağ, süreç |
| `slice-app` | Ekran | Süreç, dünya dosyası |

## Kurallar

- Arayüz kapanınca oyun sunucusu çalışmaya devam eder. Servis ayrı bir süreçtir; çalışmıyorsa arayüz, kendi yanındaki `slice-service` dosyasını başlatır.
- Servis yalnızca `127.0.0.1` dinler. İlk ileti `Hello` ve veri klasöründeki `token` dosyasının içeriğidir; yanlışsa bağlantı kapanır. Tarayıcıdan gelen (`Origin` başlıklı) bağlantı reddedilir.
- Veri klasörü: `SLICEGAME_HOME`, yoksa Windows'ta `%LOCALAPPDATA%\SliceGame`, Linux'ta `~/.local/share/slicegame`. Sunucular `servers/<id>/` altındadır. Seçilen port ve sürüm `service.json` içine yazılır.
- Minecraft EULA'sını hiçbir kod kullanıcının yerine onaylamaz. `eula.txt` yalnızca `AcceptEula` iletisiyle yazılır.
- İndirilen dosyanın özeti (hash) kaynağın verdiğiyle karşılaştırılır; tutmazsa dosya silinir.
- Bilinmeyen değer `None` olur, uydurulmaz.
- `slice-proto` değişikliği iki tarafı da etkiler: önce ana sohbette konuşulur.

## Harita karoları

Zoom 0'da bir karo 128×128 bloktur ve blok başına 4 piksel ile 512×512 PNG'dir. Her zoom adımında karo iki kat alanı kaplar, boyutu aynı kalır. `x` ve `z`, blok konumunun karo genişliğine tabana yuvarlanarak bölünmesidir.

Karo isteği `Authorization: Bearer <token>` başlığı taşır; yoksa 401 döner.

Minecraft 26.x dünya klasörü: `world/dimensions/minecraft/{overworld,the_nether,the_end}/region/r.<x>.<z>.mca` (gerçek Paper 26.3 ile görüldü). Eski sürümlerin düzeni farklıdır.

## Minecraft'ta oyuncu bilgisi

İlk sürümde eklenti gerekmez: konum, can, açlık ve seviye sunucunun kendi komutlarıyla (`data get entity`) okunur.
