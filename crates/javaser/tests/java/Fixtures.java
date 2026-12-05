// Golden fixtures for javaser.
//   java Fixtures.java gen <dir>     writes <name>.ser files produced by the JDK
//   java Fixtures.java check <dir>   reads rust-*.ser files written by Rust and prints them
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.TimeUnit;

public class Fixtures {
    static Map<String, Object> fixtures() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("integer", 42);
        m.put("long", 1234567890123L);
        m.put("boolean", Boolean.TRUE);
        m.put("string", "h\u00e9llo \u0000 \u20ac \ud83d\ude00");
        m.put("arraylist", new ArrayList<>(Arrays.asList("a", 1, null, 2.5d)));
        HashMap<String, Object> hm = new HashMap<>();
        hm.put("id", new UUID(0x0123456789abcdefL, 0xfedcba9876543210L));
        m.put("hashmap", hm);
        LinkedHashMap<String, Integer> lhm = new LinkedHashMap<>();
        lhm.put("one", 1);
        lhm.put("two", 2);
        m.put("linkedhashmap", lhm);
        m.put("date", new Date(1234567890123L));
        m.put("enum", TimeUnit.SECONDS);
        m.put("intarray", new int[]{1, 2, 3});
        m.put("stringarray", new String[]{"x", "y"});
        m.put("hashset", new HashSet<>(Collections.singleton("only")));
        List<Object> shared = new ArrayList<>();
        String s = "shared";
        shared.add(s);
        shared.add(s);
        m.put("sharedrefs", shared);
        m.put("uuid", new UUID(1L, 2L));
        m.put("exception", new IOException("boom"));
        return m;
    }

    public static void main(String[] args) throws Exception {
        Path dir = Paths.get(args[1]);
        Files.createDirectories(dir);
        if (args[0].equals("gen")) {
            for (Map.Entry<String, Object> e : fixtures().entrySet()) {
                ByteArrayOutputStream bos = new ByteArrayOutputStream();
                try (ObjectOutputStream oos = new ObjectOutputStream(bos)) {
                    oos.writeObject(e.getValue());
                }
                Files.write(dir.resolve(e.getKey() + ".ser"), bos.toByteArray());
            }
            System.out.println("generated " + fixtures().size());
        } else {
            try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir, "rust-*.ser")) {
                List<Path> files = new ArrayList<>();
                ds.forEach(files::add);
                Collections.sort(files);
                for (Path p : files) {
                    try (ObjectInputStream ois = new ObjectInputStream(new ByteArrayInputStream(Files.readAllBytes(p)))) {
                        Object o = ois.readObject();
                        String shown = o instanceof Object[] ? Arrays.deepToString((Object[]) o)
                                : o instanceof byte[] ? Arrays.toString((byte[]) o) : String.valueOf(o);
                        System.out.println(p.getFileName() + " " + (o == null ? "null" : o.getClass().getName()) + " " + shown);
                    } catch (Exception ex) {
                        System.out.println(p.getFileName() + " FAILED " + ex);
                    }
                }
            }
        }
    }
}
