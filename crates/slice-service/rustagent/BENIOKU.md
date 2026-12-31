# Rust sunucusunun içindeki uç

Oyunun kendi `HarmonyMods` klasöründen yüklenen 17 KB'lık yardımcı (`slice-canli.dll`). Oyuncunun
eşyaları, canı, açlığı, suyu ve yürüyüşü içindir. Carbon gerekmez, oyuncular bir şey kurmaz.

- **Ne söyler:** yürüyen oyuncular (saniyede en çok 10), can/açlık/su (saniyede en çok 2), bakılan
  oyuncunun kemeri, çantası ve giydikleri.
- **Ne yapar:** panelden istenen eşyayı seçilen yere koyar, taşır, canı ve açlığı değiştirir; hepsi
  oyunun kendi iş parçacığında ve oyunun kendi kurallarıyla.
- **Kiminle konuşur:** yalnızca 127.0.0.1'deki servisle; her açılışta yeni kapı ve sır.
- **Neye dokunur:** hiçbir şeye. Harmony ile yüklenir ama oyunun hiçbir işlevini yamamaz.
- **Güncellemede:** oyuna derlenmiş bağı yoktur, sınıflara adlarıyla ulaşır. Adı değişen olursa hata
  servise söylenir, sunucu çalışmayı sürdürür.
- **Servissiz açılan sunucuda** (`SLICE_CANLI` ortam değişkeni yoksa) hiçbir şey yapmaz.

DLL repodadır ki derlemek için C# derleyicisi gerekmesin; içinde yalnız `src/` vardır. `taslak/`
oyunun tek bir arayüzünün elle yazılmış imzasıdır, yalnız derlerken kullanılır. Değiştirince
`./derle.sh` çalıştır, DLL'i de gönder. `mcs` her derlemede farklı bir kimlik yazdığı için dosya
birebir aynı çıkmaz.

## Elle denemek

Oyuncusuz sunucuda denemek için `deneme/Govde.cs` sahte oyuncu gövdesi koyar. **Pakete girmez.**

```bash
mcs -target:library -out:/tmp/Rust.Harmony.dll taslak/Harmony.cs
mcs -target:library -out:<veri klasörü>/rust/HarmonyMods/govde.dll -r:/tmp/Rust.Harmony.dll deneme/Govde.cs src/Game.cs
SLICE_RUST_EV=<veri klasörü> cargo test -p slice-service --test gercek_canli -- --ignored --nocapture
```
