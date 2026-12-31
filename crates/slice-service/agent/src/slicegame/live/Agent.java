package slicegame.live;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.security.ProtectionDomain;
import java.util.List;

/**
 * Oyunla aynı Java'da çalışır, değişen blokları ve yürüyen oyuncuları anında servise söyler.
 *
 * Kural: oyuna zarar verme. Bir şey bulunamazsa ya da ters giderse sessizce çekilir, servis eski
 * yoldan (dünya dosyaları ve konsol) devam eder. Oyunun dosyalarına dokunmaz, ağda yalnızca
 * servisin 127.0.0.1'deki kapısına bağlanır.
 */
public final class Agent {
    private static final String CHUNK = "net/minecraft/world/level/chunk/LevelChunk";
    private static final String SERVER = "net/minecraft/server/MinecraftServer";
    private static final String BLOCK =
        "(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;";

    private Agent() {}

    /** `path`: ilk satırı kapı numarası, ikincisi sır olan dosya. */
    public static void premain(String path, Instrumentation game) {
        try {
            List<String> lines = Files.readAllLines(Paths.get(path), StandardCharsets.UTF_8);
            Wire.start(Integer.parseInt(lines.get(0).trim()), lines.get(1).trim());
            game.addTransformer(new Hooks());
        } catch (Throwable e) {
            // Servis bağlanılmadığını kendisi görür.
        }
    }

    private static final class Hooks implements ClassFileTransformer {
        @Override
        public byte[] transform(
            ClassLoader loader, String name, Class<?> old, ProtectionDomain from, byte[] bytes
        ) {
            boolean chunk = CHUNK.equals(name);
            if (!chunk && !SERVER.equals(name)) return null;
            try {
                // Oyunun yükleyicisi bizi göremiyorsa çağrı oyunu çökertirdi.
                if (Class.forName(Hook.class.getName(), false, loader) != Hook.class) return null;
                byte[] out = chunk
                    ? Patch.enter(bytes, "setBlockState", BLOCK, "block", 2)
                    : Patch.enter(bytes, "tickServer", "(Ljava/util/function/BooleanSupplier;", "tick", 1);
                Wire.send((chunk ? "H\tblock\t" : "H\ttick\t") + (out != null));
                return out;
            } catch (Throwable e) {
                Wire.send("H\t" + (chunk ? "block" : "tick") + "\tfalse\t" + e);
                return null;
            }
        }
    }
}
