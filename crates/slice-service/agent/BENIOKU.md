# Oyunun içindeki aracı

Minecraft sunucusu açılırken Java'ya `-javaagent` ile takılan 14 KB'lık yardımcı. Haritanın ve
oyuncu ekranının anında güncellenmesi içindir. Oyuncuların bir şey kurması gerekmez; mod ya da
eklenti değildir, listelerde görünmez.

- **Ne söyler:** değişen bloklar (aynı tikte), yürüyen oyuncular (saniyede en çok 10), bakılan
  oyuncunun çantası.
- **Ne yapar:** panelden istenen eşya taşımayı, can ve açlık değişikliğini oyunun kendi iş
  parçacığında uygular.
- **Kiminle konuşur:** yalnızca 127.0.0.1'deki servisle; her açılışta yeni kapı ve sır
  (`slice-canli.txt`).
- **Neye dokunur:** `LevelChunk.setBlockState` ve `MinecraftServer.tickServer`'ın başına birer
  çağrı ekler. Oyunun dosyaları değişmez, içinde oyunun kodu yoktur.
- **Hangi sürümler:** sınıf adları açık olanlar. Vanilla ve Fabric 26.1+, Paper 1.20.5+, NeoForge
  1.20.2+, Forge 1.20.6+. Ötekiler eski yoldan yürür: dünya dosyaları ve konsol.
- **Ters giderse:** hata oyuna dönmez, aracı susar. Sunucu aracı yüzünden açılamazsa servis bir kez
  de onsuz dener ve hatırlar (`slice-canli.json`).

`slice-live.jar` repodadır ki derlemek için JDK gerekmesin; kaynağı `src/`. Değiştirince
`./derle.sh` çalıştır, jar'ı da gönder.
