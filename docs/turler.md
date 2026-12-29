# Sunucu türleri ve oyun ayarları

| Tür | Kaynak | Ek |
|---|---|---|
| Paper | `fill.papermc.io/v3` | Eklenti, `plugins/` |
| Vanilla | `piston-meta.mojang.com` (`server.jar`, SHA-1) | Yok |
| Fabric | `meta.fabricmc.net` | Mod, `mods/` |
| Forge | `maven.minecraftforge.net`, `promotions_slim.json` | Mod, `mods/` |
| NeoForge | `maven.neoforged.net` | Mod, `mods/` |

## Gerçek 26.3'te görülenler (Paper)

- Gamerule adları alt çizgili oldu; eskiler `Incorrect argument for command` verir. Çalışanlar: `keep_inventory`, `mob_griefing`, `pvp`, `fire_spread_radius_around_player` (varsayılan 128), `random_tick_speed`, `players_sleeping_percentage`, `advance_time`, `advance_weather`, `spawn_monsters`, `spawn_phantoms`, `fall_damage`.
- Okuma: `gamerule X` → `Game rule X is currently set to V`. Yazma: `gamerule X V` → `Game rule X is now set to V`.
- `difficulty` → `The difficulty is Easy`; `difficulty hard` → `The difficulty has been set to Hard`.
- `gamerule` tek başına liste vermez.
- `allow-flight`, `view-distance` ve yeni gelenlerin kipi `server.properties` içindedir.
