package slicegame.live;

import java.io.BufferedReader;
import java.io.BufferedWriter;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;

/** Servisle konuşulan hat: satır satır, alanlar sekmeyle ayrılır. Oyunu hiç bekletmez. */
final class Wire {
    private static final BlockingQueue<String> OUT = new LinkedBlockingQueue<>(4096);
    private static volatile boolean closed;

    private Wire() {}

    static void start(int port, String secret) {
        Thread thread = new Thread(() -> run(port, secret), "SliceGame");
        thread.setDaemon(true);
        thread.start();
    }

    /** Servis yetişemezse satır atılır ve kaybolduğu söylenir; oyun beklemez. */
    static void send(String line) {
        if (closed) return;
        if (!OUT.offer(line)) {
            OUT.clear();
            OUT.offer("K");
        }
    }

    private static void run(int port, String secret) {
        try (Socket socket = new Socket()) {
            InetAddress here = InetAddress.getByAddress(new byte[] {127, 0, 0, 1});
            socket.connect(new InetSocketAddress(here, port), 5000);
            socket.setTcpNoDelay(true);
            BufferedReader in = new BufferedReader(
                new InputStreamReader(socket.getInputStream(), StandardCharsets.UTF_8));
            Thread reader = new Thread(() -> listen(in, socket), "SliceGame dinleyici");
            reader.setDaemon(true);
            reader.start();
            BufferedWriter out = new BufferedWriter(
                new OutputStreamWriter(socket.getOutputStream(), StandardCharsets.UTF_8));
            out.write(secret + "\n");
            // Oyun geç açılabilir; servis bizi beklemesin.
            out.flush();
            while (true) {
                String line = OUT.take();
                do {
                    out.write(line);
                    out.write('\n');
                    line = OUT.poll();
                } while (line != null);
                out.flush();
            }
        } catch (Throwable e) {
            // Servis kapandı; oyun etkilenmez.
        } finally {
            closed = true;
            Hook.watch(false);
            OUT.clear();
        }
    }

    private static void listen(BufferedReader in, Socket socket) {
        try {
            for (String line; (line = in.readLine()) != null; ) {
                String[] parts = line.split("\t", -1);
                switch (parts[0]) {
                    case "W":
                        Hook.watch("1".equals(parts[1]));
                        break;
                    case "S":
                        Hook.select(parts[1].isEmpty() ? null : parts[1]);
                        break;
                    case "M":
                        Hook.move(parts[1], parts[2], parts[3], parts[4]);
                        break;
                    default:
                        break;
                }
            }
        } catch (Throwable e) {
            // Aşağıda kapanır.
        }
        try {
            socket.close();
        } catch (Throwable e) {
            // Zaten kapalı.
        }
        send("");
    }
}
