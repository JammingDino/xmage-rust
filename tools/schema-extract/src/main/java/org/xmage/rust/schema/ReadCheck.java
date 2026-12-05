package org.xmage.rust.schema;

/*
 * Interop check for the Rust encoder: reads every *.ser in <dir> (written by
 * `XMAGE_PROTO_DUMP=<dir> cargo test -p xmage-proto dump_samples`) with the real classes,
 * prints a summary, and writes each object back as <name>.java.ser for the Rust side
 * (`cargo test -p xmage-proto read_java_samples`).
 *
 * Run: check.cmd <dir> [libDir]   (or: java -cp "target\schema-extract.jar;<libDir>\*" org.xmage.rust.schema.ReadCheck <dir>)
 */

import java.io.*;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.Arrays;
import java.util.Map;
import java.util.Collection;

public final class ReadCheck {
    public static void main(String[] args) throws Exception {
        File dir = new File(args[0]);
        File[] files = dir.listFiles((d, n) -> n.endsWith(".ser") && !n.endsWith(".java.ser"));
        if (files == null) throw new IOException("no dir " + dir);
        Arrays.sort(files);
        int failed = 0;
        for (File f : files) {
            try (ObjectInputStream in = new ObjectInputStream(new FileInputStream(f))) {
                Object o = in.readObject();
                System.out.println("OK   " + f.getName() + " -> " + o.getClass().getName() + " " + summary(o));
                String back = f.getName().replace(".ser", ".java.ser");
                try (ObjectOutputStream out = new ObjectOutputStream(new FileOutputStream(new File(dir, back)))) {
                    out.writeObject(o);
                }
            } catch (Throwable t) {
                failed++;
                System.out.println("FAIL " + f.getName() + ": " + t);
            }
        }
        System.out.println(failed == 0 ? "all ok" : failed + " failed");
        System.exit(failed == 0 ? 0 : 1);
    }

    private static String summary(Object o) {
        if (o instanceof Map<?, ?> m) return "map size=" + m.size() + " " + m.values().stream().map(ReadCheck::shortFields).toList();
        if (o instanceof Collection<?> c) return "collection " + c;
        if (o instanceof Throwable t) return "message=" + t.getMessage();
        return shortFields(o);
    }

    private static String shortFields(Object o) {
        StringBuilder sb = new StringBuilder("{");
        int n = 0;
        for (Class<?> c = o.getClass(); c != null && c != Object.class; c = c.getSuperclass()) {
            for (Field f : c.getDeclaredFields()) {
                if (Modifier.isStatic(f.getModifiers())) continue;
                try {
                    f.setAccessible(true);
                    Object v = f.get(o);
                    if (v == null || v instanceof Boolean b && !b || v instanceof Number num && num.longValue() == 0) continue;
                    String s = v.getClass().isArray() ? v.getClass().getSimpleName() : String.valueOf(v);
                    if (s.length() > 40) s = s.substring(0, 40) + "...";
                    if (n++ > 0) sb.append(", ");
                    sb.append(f.getName()).append('=').append(s);
                    if (n >= 8) return sb.append(", ...}").toString();
                } catch (Throwable ignored) {
                }
            }
        }
        return sb.append('}').toString();
    }
}
