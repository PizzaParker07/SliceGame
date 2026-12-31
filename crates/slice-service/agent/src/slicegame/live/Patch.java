package slicegame.live;

import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;

/**
 * Sınıf dosyasında bir yöntemin başına {@link Hook} çağrısı ekler. Java'nın kendi aracı yalnız 24
 * ve sonrasında var, oyunlar 8'den başlıyor; gereken tek değişiklik de bu.
 *
 * Eklenen kod 8 bayttır: dörde bölündüğü için `switch` hizaları bozulmaz, atlamalar göreli olduğu
 * için aynen kalır. Kayan tablolar: istisnalar, satırlar, değişkenler ve ilk yığın karesi.
 */
final class Patch {
    private static final int ADDED = 8;

    private final ByteBuffer in;
    private final byte[] bytes;
    private final ByteArrayOutputStream raw = new ByteArrayOutputStream();
    private final DataOutputStream out = new DataOutputStream(raw);
    private String[] texts;
    private boolean found;

    private Patch(byte[] bytes) {
        this.bytes = bytes;
        this.in = ByteBuffer.wrap(bytes);
    }

    /** `args`: nesne ve ilk parametreler, `Object` olarak verilir. Yöntem yoksa `null`. */
    static byte[] enter(byte[] bytes, String method, String shape, String hook, int args)
        throws IOException {
        Patch patch = new Patch(bytes);
        patch.run(method, shape, hook, args);
        return patch.found ? patch.raw.toByteArray() : null;
    }

    private void run(String method, String shape, String hook, int args) throws IOException {
        copy(8);
        int count = in.getShort() & 0xFFFF;
        if (count + 6 > 0xFFFF) return;
        texts = new String[count];
        int start = in.position();
        for (int i = 1; i < count; i++) {
            int tag = in.get() & 0xFF;
            switch (tag) {
                case 1:
                    byte[] text = new byte[in.getShort() & 0xFFFF];
                    in.get(text);
                    texts[i] = new String(text, StandardCharsets.UTF_8);
                    break;
                case 3: case 4: case 9: case 10: case 11: case 12: case 17: case 18:
                    skip(4);
                    break;
                case 5: case 6:
                    skip(8);
                    i++;
                    break;
                case 7: case 8: case 16: case 19: case 20:
                    skip(2);
                    break;
                case 15:
                    skip(3);
                    break;
                default:
                    throw new IOException("bilinmeyen sabit " + tag);
            }
        }
        out.writeShort(count + 6);
        out.write(bytes, start, in.position() - start);
        text(Hook.class.getName().replace('.', '/'));
        out.writeByte(7);
        out.writeShort(count);
        text(hook);
        StringBuilder type = new StringBuilder("(");
        for (int i = 0; i < args; i++) type.append("Ljava/lang/Object;");
        text(type.append(")V").toString());
        out.writeByte(12);
        out.writeShort(count + 2);
        out.writeShort(count + 3);
        out.writeByte(10);
        out.writeShort(count + 1);
        out.writeShort(count + 4);
        int call = count + 5;

        copy(6);
        copy(2 * copyShort());
        for (int fields = copyShort(); fields > 0; fields--) {
            copy(6);
            for (int left = copyShort(); left > 0; left--) attribute();
        }
        for (int methods = copyShort(); methods > 0; methods--) {
            copy(2);
            String name = texts[copyShort()], kind = texts[copyShort()];
            boolean ours = method.equals(name) && kind.startsWith(shape);
            for (int left = copyShort(); left > 0; left--) {
                if (ours && "Code".equals(texts[in.getShort(in.position()) & 0xFFFF])) {
                    code(call, args);
                    found = true;
                } else {
                    attribute();
                }
            }
        }
        copy(in.remaining());
    }

    private void code(int call, int args) throws IOException {
        copy(2);
        in.getInt();
        Patch body = new Patch(bytes);
        body.texts = texts;
        body.in.position(in.position());
        body.out.writeShort(Math.max(body.in.getShort() & 0xFFFF, args));
        body.copy(2);
        int length = body.in.getInt();
        if (length + ADDED > 0xFFFF) throw new IOException("yöntem çok uzun");
        body.out.writeInt(length + ADDED);
        for (int i = 0; i < args; i++) body.out.writeByte(0x2A + i); // aload_0, aload_1
        body.out.writeByte(0xB8); // invokestatic
        body.out.writeShort(call);
        for (int i = args + 3; i < ADDED; i++) body.out.writeByte(0); // nop
        body.copy(length);
        for (int left = body.copyShort(); left > 0; left--) {
            for (int i = 0; i < 3; i++) body.shifted();
            body.copy(2);
        }
        for (int left = body.copyShort(); left > 0; left--) body.table();
        out.writeInt(body.raw.size());
        body.raw.writeTo(out);
        in.position(body.in.position());
    }

    /** Yöntemin içindeki tablolardan yer gösterenler. */
    private void table() throws IOException {
        String name = texts[in.getShort(in.position()) & 0xFFFF];
        if ("LineNumberTable".equals(name) || "LocalVariableTable".equals(name)
            || "LocalVariableTypeTable".equals(name)) {
            int rest = "LineNumberTable".equals(name) ? 2 : 8;
            copy(6);
            for (int left = copyShort(); left > 0; left--) {
                shifted();
                copy(rest);
            }
        } else if ("StackMapTable".equals(name)) {
            copy(2);
            int length = in.getInt(), end = in.position() + length;
            Patch frames = new Patch(bytes);
            frames.in.position(in.position());
            if (frames.copyShort() > 0) frames.first();
            frames.copy(end - frames.in.position());
            out.writeInt(frames.raw.size());
            frames.raw.writeTo(out);
            in.position(end);
        } else {
            attribute();
        }
    }

    /** Karelerin yeri bir öncekine göredir, ilki kayınca hepsi kayar. */
    private void first() throws IOException {
        int tag = in.get() & 0xFF;
        if (tag < 128) {
            boolean one = tag >= 64;
            int at = (tag & 63) + ADDED;
            if (at < 64) {
                out.writeByte(at + (one ? 64 : 0));
            } else {
                out.writeByte(one ? 247 : 251);
                out.writeShort(at);
            }
        } else {
            out.writeByte(tag);
            shifted();
        }
    }

    private void attribute() throws IOException {
        copy(2);
        int length = in.getInt();
        out.writeInt(length);
        copy(length);
    }

    private void shifted() throws IOException {
        out.writeShort((in.getShort() & 0xFFFF) + ADDED);
    }

    private int copyShort() throws IOException {
        int value = in.getShort() & 0xFFFF;
        out.writeShort(value);
        return value;
    }

    private void text(String text) throws IOException {
        out.writeByte(1);
        out.writeUTF(text);
    }

    private void copy(int count) {
        raw.write(bytes, in.position(), count);
        skip(count);
    }

    private void skip(int count) {
        in.position(in.position() + count);
    }
}
