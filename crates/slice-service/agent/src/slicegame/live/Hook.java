package slicegame.live;

import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Queue;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedQueue;

/** Oyunun çağırdığı yer. Buradan hiçbir hata oyuna geri dönmez. */
public final class Hook {
    /** Bir tikte anlatılan en çok blok; gerisi sonraki tike kalır. */
    private static final int MOST = 20_000;
    /** Bu kadar birikirse bırakılır, harita dosyadan tamamlanır. */
    private static final int FULL = 400_000;

    private static final Map<String, Method> METHODS = new ConcurrentHashMap<>();
    /** Türü (M taşı, V can), numarası, oyuncu ve gerisi. */
    private static final Queue<String[]> MOVES = new ConcurrentLinkedQueue<>();
    private static final Map<String, String> PLACES = new HashMap<>();
    private static final Set<String> WALKING = new HashSet<>();

    private static volatile boolean watched;
    /** Hat koptu ya da bir şey ters gitti. */
    private static volatile boolean silent;
    private static volatile String selected;
    private static Set<Spot> spots = new LinkedHashSet<>();
    private static Constructor<?> pos;
    private static String bag = "";
    private static long ticks;

    private Hook() {}

    static void watch(boolean on) {
        watched = on;
    }

    static void end() {
        silent = true;
        watched = false;
        selected = null;
        synchronized (Hook.class) {
            spots.clear();
        }
    }

    static void select(String player) {
        selected = player;
    }

    static void order(String[] line) {
        MOVES.add(line);
    }

    /** {@code LevelChunk.setBlockState}'in başı; blok birazdan değişecek. */
    public static void block(Object chunk, Object at) {
        if (silent) return;
        try {
            Spot spot = new Spot(chunk, number(at, "getX"), number(at, "getY"), number(at, "getZ"));
            if (pos == null) pos = blockPos(at);
            synchronized (Hook.class) {
                if (spots.size() < FULL) spots.add(spot);
            }
        } catch (Throwable e) {
            fail("block", e);
        }
    }

    /** {@code MinecraftServer.tickServer}'ın başı; hep oyunun kendi iş parçacığında. */
    public static void tick(Object server) {
        try {
            ticks++;
            // Bloklar uygulama kapalıyken de söylenir: açılınca harita doğru olsun.
            if (!silent) blocks();
            if (!watched && !PLACES.isEmpty()) {
                // Yeniden bakılınca herkesin yeri baştan söylensin.
                PLACES.clear();
                WALKING.clear();
            }
            for (String[] move; (move = MOVES.poll()) != null; ) {
                if (move[0].equals("V")) vitals(server, move);
                else swap(server, move);
            }
            if (watched && ticks % 2 == 0) people(server);
            if (ticks % 4 == 0) bag(server);
        } catch (Throwable e) {
            fail("tick", e);
        }
    }

    private static void blocks() throws Exception {
        List<Spot> now = new ArrayList<>();
        synchronized (Hook.class) {
            if (spots.isEmpty()) return;
            if (spots.size() <= MOST) {
                now.addAll(spots);
                spots = new LinkedHashSet<>();
            } else {
                java.util.Iterator<Spot> all = spots.iterator();
                while (now.size() < MOST) {
                    now.add(all.next());
                    all.remove();
                }
            }
        }
        // Dünya, sonra blok durumu; aynı blok bir kez yazılır.
        Map<String, StringBuilder> lines = new LinkedHashMap<>();
        for (Spot spot : now) {
            Object level = call(spot.chunk, "getLevel");
            Object state = call(spot.chunk, "getBlockState", pos.newInstance(spot.x, spot.y, spot.z));
            String key = world(level) + "\t" + state;
            StringBuilder line = lines.computeIfAbsent(key, k -> new StringBuilder());
            if (line.length() > 0) line.append(';');
            line.append(spot.x).append(',').append(spot.y).append(',').append(spot.z);
        }
        for (Map.Entry<String, StringBuilder> line : lines.entrySet()) {
            Wire.send("B\t" + line.getKey() + "\t" + line.getValue());
        }
        // Birlikte değişenler birlikte çizilsin.
        Wire.send("F");
    }

    private static void people(Object server) throws Exception {
        Map<String, String> seen = new HashMap<>();
        boolean moved = false;
        for (Object player : players(server)) {
            String name = (String) call(player, "getScoreboardName");
            String place = String.format(Locale.ROOT, "%s\t%.3f\t%.3f\t%.3f\t%.1f",
                world(call(player, "level")), call(player, "getX"), call(player, "getY"),
                call(player, "getZ"), call(player, "getYRot"));
            seen.put(name, place);
            boolean still = place.equals(PLACES.get(name));
            // Durduğu yer bir kez daha söylenir: izleyen, yürüyüşü boşuna sürdürmesin.
            if (still && !WALKING.remove(name)) continue;
            if (!still) WALKING.add(name);
            Wire.send("P\t" + name + "\t" + place);
            moved = true;
        }
        PLACES.clear();
        PLACES.putAll(seen);
        if (moved) Wire.send("G");
    }

    /** Seçili oyuncunun çantası, değişince. */
    private static void bag(Object server) throws Exception {
        String name = selected;
        if (name == null) {
            bag = "";
            return;
        }
        Object player = find(server, name);
        if (player == null) return;
        Object inventory = call(player, "getInventory");
        int size = number(inventory, "getContainerSize");
        StringBuilder line = new StringBuilder("E\t").append(name).append('\t');
        for (int i = 0; i < size; i++) {
            Object stack = call(inventory, "getItem", i);
            if ((Boolean) call(stack, "isEmpty")) continue;
            line.append(i).append(' ').append(call(stack, "getItem")).append(' ')
                .append(call(stack, "getCount")).append(';');
        }
        String now = line.toString();
        if (now.equals(bag)) return;
        bag = now;
        Wire.send(now);
    }

    /** İki yerin eşyasını değiştirir; ikisi de aynı tikte olduğu için hiçbir şey kaybolmaz. */
    private static void swap(Object server, String[] move) {
        try {
            Object player = find(server, move[2]);
            if (player == null) {
                Wire.send("M\t" + move[1] + "\tgone");
                return;
            }
            Object inventory = call(player, "getInventory");
            int from = Integer.parseInt(move[3]), to = Integer.parseInt(move[4]);
            Object one = call(inventory, "getItem", from), other = call(inventory, "getItem", to);
            Method set = method(inventory.getClass(), "setItem", 2);
            set.invoke(inventory, from, other);
            set.invoke(inventory, to, one);
            Wire.send("M\t" + move[1] + "\tdone");
        } catch (Throwable e) {
            Wire.send("M\t" + move[1] + "\tfail\t" + e);
        }
    }

    /** Can ve açlık; "-" dokunma demektir. Oyun değişikliği oyuncuya kendisi bildirir. */
    private static void vitals(Object server, String[] line) {
        try {
            Object player = find(server, line[2]);
            if (player == null || (Boolean) call(player, "isDeadOrDying")) {
                Wire.send("M\t" + line[1] + (player == null ? "\tgone" : "\tdead"));
                return;
            }
            if (!line[3].equals("-")) call(player, "setHealth", Float.parseFloat(line[3]));
            if (!line[4].equals("-")) {
                call(call(player, "getFoodData"), "setFoodLevel", Integer.parseInt(line[4]));
            }
            Wire.send("M\t" + line[1] + "\tdone");
        } catch (Throwable e) {
            Wire.send("M\t" + line[1] + "\tfail\t" + e);
        }
    }

    private static List<?> players(Object server) throws Exception {
        return new ArrayList<>((List<?>) call(call(server, "getPlayerList"), "getPlayers"));
    }

    private static Object find(Object server, String name) throws Exception {
        for (Object player : players(server)) {
            if (name.equals(call(player, "getScoreboardName"))) return player;
        }
        return null;
    }

    /** "ResourceKey[minecraft:dimension / minecraft:the_nether]" içinden son ad. */
    private static String world(Object level) throws Exception {
        String key = String.valueOf(call(level, "dimension"));
        int at = key.lastIndexOf(' ');
        return key.substring(at + 1).replace("]", "");
    }

    private static Constructor<?> blockPos(Object at) throws Exception {
        for (Class<?> c = at.getClass(); c != null; c = c.getSuperclass()) {
            if (c.getSimpleName().equals("BlockPos")) {
                Constructor<?> made = c.getConstructor(int.class, int.class, int.class);
                made.setAccessible(true);
                return made;
            }
        }
        throw new NoSuchMethodException("BlockPos");
    }

    private static int number(Object of, String name) throws Exception {
        return ((Number) call(of, name)).intValue();
    }

    private static Object call(Object of, String name, Object... args) throws Exception {
        return method(of.getClass(), name, args.length).invoke(of, args);
    }

    private static Method method(Class<?> type, String name, int args) throws Exception {
        String key = System.identityHashCode(type) + name + args;
        Method known = METHODS.get(key);
        if (known != null && known.getDeclaringClass().isAssignableFrom(type)) return known;
        for (Method method : type.getMethods()) {
            if (method.getName().equals(name) && method.getParameterCount() == args
                && !method.isBridge()) {
                try {
                    method.setAccessible(true);
                } catch (RuntimeException e) {
                    // Açık modülde gerek de yoktur.
                }
                METHODS.put(key, method);
                return method;
            }
        }
        throw new NoSuchMethodException(type.getName() + "." + name);
    }

    /** Bir kez söylenir ve o kanca susar: aynı hata her tikte yinelenirdi. */
    private static void fail(String where, Throwable e) {
        end();
        Wire.send("X\t" + where + "\t" + String.valueOf(e).replace('\n', ' ').replace('\t', ' '));
    }

    private static final class Spot {
        final Object chunk;
        final int x, y, z;

        Spot(Object chunk, int x, int y, int z) {
            this.chunk = chunk;
            this.x = x;
            this.y = y;
            this.z = z;
        }

        @Override
        public int hashCode() {
            return (System.identityHashCode(chunk) * 31 + y) * 31 + x * 17 + z;
        }

        @Override
        public boolean equals(Object other) {
            if (!(other instanceof Spot)) return false;
            Spot spot = (Spot) other;
            return spot.chunk == chunk && spot.x == x && spot.y == y && spot.z == z;
        }
    }
}
