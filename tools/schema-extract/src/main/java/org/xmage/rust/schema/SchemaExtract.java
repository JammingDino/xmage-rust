package org.xmage.rust.schema;

/*
 * XMage wire-schema extractor.
 *
 * Build:  D:\xmage\tools\apache-maven-3.9.11\bin\mvn.cmd -q -f rust\tools\schema-extract\pom.xml package
 * Run:    java -jar rust\tools\schema-extract\target\schema-extract.jar <libDir> <out.json>
 *   e.g.  java -jar rust\tools\schema-extract\target\schema-extract.jar D:\xmage\xmage\mage-server\lib rust\schema\xmage-wire.json
 * (or use rust\tools\schema-extract\run.cmd / run.sh, which build and run in one go)
 *
 * <libDir> is any directory containing the server jars (mage-common-*.jar, mage-*.jar,
 * jboss-remoting-*.jar, ...). All *.jar files in it are put on a URLClassLoader; classes are
 * loaded WITHOUT initialisation. The stream view of each class comes from
 * java.io.ObjectStreamClass.lookupAny(), i.e. exactly what ObjectOutputStream would write.
 *
 * Output is deterministic: classes sorted by name, methods in (name, signature) order.
 */

import java.io.Externalizable;
import java.io.File;
import java.io.IOException;
import java.io.ObjectInputStream;
import java.io.ObjectOutputStream;
import java.io.ObjectStreamClass;
import java.io.ObjectStreamField;
import java.io.Serializable;
import java.lang.reflect.Field;
import java.lang.reflect.GenericArrayType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.ParameterizedType;
import java.lang.reflect.Type;
import java.lang.reflect.TypeVariable;
import java.lang.reflect.WildcardType;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.*;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public final class SchemaExtract {

    static final String[] MAGE_ROOTS = {
            "mage.interfaces.callback.ClientCallback",
            "mage.interfaces.callback.ClientCallbackMethod",
            "mage.MageException",
            "mage.game.GameException",
            "mage.utils.MageVersion",
            "mage.players.net.UserData",
            "mage.remote.traffic.ZippedObjectImpl",
            "org.jboss.remoting.InvocationRequest",
            "org.jboss.remoting.InvocationResponse",
            "org.jboss.remoting.InvokerLocator",
            "org.jboss.remoting.invocation.NameBasedInvocation",
            "org.jboss.remoting.invocation.InternalInvocation",
            "org.jboss.remoting.invocation.OnewayInvocation",
            "org.jboss.remoting.callback.Callback",
    };

    static final String[] JDK_ROOTS = {
            "java.lang.Boolean", "java.lang.Byte", "java.lang.Short", "java.lang.Integer", "java.lang.Long",
            "java.lang.Float", "java.lang.Double", "java.lang.Number", "java.lang.Character", "java.lang.Enum",
            "java.lang.Throwable", "java.lang.Exception", "java.lang.RuntimeException",
            "java.lang.StackTraceElement",
            "java.util.ArrayList", "java.util.LinkedList", "java.util.HashMap", "java.util.LinkedHashMap",
            "java.util.TreeMap", "java.util.Hashtable", "java.util.HashSet", "java.util.LinkedHashSet",
            "java.util.TreeSet", "java.util.UUID", "java.util.Date", "java.util.Properties", "java.util.EnumMap",
            "java.util.EnumSet", "java.util.RegularEnumSet",
            "java.util.Collections$UnmodifiableList", "java.util.Collections$UnmodifiableRandomAccessList",
            "java.util.Collections$UnmodifiableCollection", "java.util.Collections$UnmodifiableSet",
            "java.util.Collections$UnmodifiableMap",
            "java.util.Collections$SynchronizedList", "java.util.Collections$SynchronizedRandomAccessList",
            "java.util.Collections$SynchronizedCollection",
            "java.util.Collections$EmptyList", "java.util.Collections$EmptyMap", "java.util.Collections$EmptySet",
            "java.util.Collections$SingletonList", "java.util.Arrays$ArrayList",
            "java.util.concurrent.ConcurrentHashMap", "java.util.concurrent.ConcurrentHashMap$Segment",
            "java.util.concurrent.CopyOnWriteArrayList", "java.util.concurrent.ConcurrentLinkedQueue",
            "java.net.InetAddress", "java.net.Inet4Address", "java.io.IOException",
    };

    /**
     * ClientCallbackMethod does not declare a payload type. This map is curated from
     * Mage.Client/src/main/java/mage/client/remote/CallbackClientImpl.java (the casts applied to
     * callback.getData()). Constants not listed here: payload unknown/unused (null).
     */
    static final Map<String, String> CALLBACK_DATA = new LinkedHashMap<>();

    static {
        String tcm = "mage.view.TableClientMessage", gcm = "mage.view.GameClientMessage";
        for (String s : new String[]{"START_GAME", "START_TOURNAMENT", "SHOW_TOURNAMENT", "WATCHGAME", "JOINED_TABLE",
                "SIDEBOARD", "VIEW_LIMITED_DECK", "VIEW_SIDEBOARD", "CONSTRUCT", "START_DRAFT"})
            CALLBACK_DATA.put(s, tcm);
        for (String s : new String[]{"GAME_OVER", "GAME_ASK", "GAME_TARGET", "GAME_SELECT", "GAME_CHOOSE_PILE",
                "GAME_CHOOSE_CHOICE", "GAME_PLAY_MANA", "GAME_PLAY_XMANA", "GAME_GET_AMOUNT", "GAME_GET_MULTI_AMOUNT",
                "GAME_UPDATE_AND_INFORM", "GAME_INFORM_PERSONAL"})
            CALLBACK_DATA.put(s, gcm);
        CALLBACK_DATA.put("CHATMESSAGE", "mage.view.ChatMessage");
        CALLBACK_DATA.put("SERVER_MESSAGE", "mage.view.ChatMessage");
        CALLBACK_DATA.put("GAME_INIT", "mage.view.GameView");
        CALLBACK_DATA.put("GAME_UPDATE", "mage.view.GameView");
        CALLBACK_DATA.put("REPLAY_INIT", "mage.view.GameView");
        CALLBACK_DATA.put("REPLAY_UPDATE", "mage.view.GameView");
        CALLBACK_DATA.put("REPLAY_DONE", "java.lang.String");
        CALLBACK_DATA.put("GAME_ERROR", "java.lang.String");
        CALLBACK_DATA.put("SHOW_USERMESSAGE", "java.util.List<java.lang.String>");
        CALLBACK_DATA.put("GAME_CHOOSE_ABILITY", "mage.view.AbilityPickerView");
        CALLBACK_DATA.put("END_GAME_INFO", "mage.view.GameEndView");
        CALLBACK_DATA.put("DRAFT_INIT", "mage.view.DraftClientMessage");
        CALLBACK_DATA.put("DRAFT_PICK", "mage.view.DraftClientMessage");
        CALLBACK_DATA.put("DRAFT_UPDATE", "mage.view.DraftClientMessage");
        CALLBACK_DATA.put("USER_REQUEST_DIALOG", "mage.view.UserRequestMessage");
    }

    /**
     * Interface / abstract types for which we do NOT pull in implementations (they would drag in the
     * whole game engine; they are not sent to clients in practice).
     */
    static final Set<String> NO_IMPL_EXPANSION = Set.of(
            "mage.cards.Card", "mage.MageObject", "mage.game.Game", "mage.players.Player",
            "mage.abilities.Ability", "mage.abilities.effects.Effect", "mage.target.Target");

    private final ClassLoader loader;
    /** All class names in the mage-common and mage jars (for implementation discovery). */
    private final List<String> mageClassIndex = new ArrayList<>();
    /** Referenced types that are not written to the stream themselves (interfaces, non-serializable). */
    private final TreeMap<String, String> skipped = new TreeMap<>();
    private final TreeMap<String, Map<String, Object>> classes = new TreeMap<>();
    private final TreeMap<String, String> errors = new TreeMap<>();
    private final Deque<String> queue = new ArrayDeque<>();
    private final Set<String> seen = new HashSet<>();

    SchemaExtract(ClassLoader loader) {
        this.loader = loader;
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 2) {
            System.err.println("usage: java -jar schema-extract.jar <libDir> <out.json>");
            System.exit(2);
        }
        File libDir = new File(args[0]);
        File[] jars = libDir.listFiles((d, n) -> n.endsWith(".jar"));
        if (jars == null || jars.length == 0) {
            System.err.println("no jars in " + libDir);
            System.exit(2);
        }
        Arrays.sort(jars);
        URL[] urls = new URL[jars.length];
        for (int i = 0; i < jars.length; i++) urls[i] = jars[i].toURI().toURL();
        URLClassLoader cl = new URLClassLoader(urls, ClassLoader.getPlatformClassLoader());

        SchemaExtract x = new SchemaExtract(cl);

        // generatedFrom / mageVersion
        List<String> from = new ArrayList<>();
        String mageVersion = null;
        Pattern interesting = Pattern.compile("^(mage-common|mage|jboss-remoting|jboss-serialization)-(.+)\\.jar$");
        List<File> viewJars = new ArrayList<>();
        for (File j : jars) {
            Matcher m = interesting.matcher(j.getName());
            if (m.matches()) {
                from.add(j.getName());
                if (m.group(1).equals("mage-common")) {
                    mageVersion = m.group(2);
                    viewJars.add(j);
                }
                if (m.group(1).equals("mage-common") || m.group(1).equals("mage")) {
                    try (JarFile jf = new JarFile(j)) {
                        for (Enumeration<JarEntry> e = jf.entries(); e.hasMoreElements(); ) {
                            String n = e.nextElement().getName();
                            if (n.endsWith(".class") && !n.contains("module-info")) {
                                x.mageClassIndex.add(n.substring(0, n.length() - 6).replace('/', '.'));
                            }
                        }
                    }
                }
            }
        }
        Collections.sort(x.mageClassIndex);
        from.add("jdk " + System.getProperty("java.version"));

        // roots
        for (String r : MAGE_ROOTS) x.enqueue(r);
        for (String r : JDK_ROOTS) x.enqueue(r);
        for (File j : viewJars) {
            try (JarFile jf = new JarFile(j)) {
                List<String> names = new ArrayList<>();
                for (Enumeration<JarEntry> e = jf.entries(); e.hasMoreElements(); ) {
                    String n = e.nextElement().getName();
                    if (n.startsWith("mage/view/") && n.endsWith(".class") && n.indexOf('/', "mage/view/".length()) < 0) {
                        names.add(n.substring(0, n.length() - 6).replace('/', '.'));
                    }
                }
                Collections.sort(names);
                for (String n : names) x.enqueue(n);
            }
        }
        for (String v : CALLBACK_DATA.values()) {
            if (v.startsWith("mage.")) x.enqueue(v);
        }

        List<Map<String, Object>> serverMethods = x.mageServer();
        List<Map<String, Object>> callbacks = x.callbackMethods();

        x.drain();

        Map<String, Object> root = new LinkedHashMap<>();
        root.put("generatedFrom", String.join(", ", from));
        root.put("mageVersion", mageVersion);
        root.put("classCount", x.classes.size());
        root.put("classes", new ArrayList<>(x.classes.values()));
        root.put("mageServer", serverMethods);
        root.put("callbackMethods", callbacks);
        Map<String, Object> errs = new LinkedHashMap<>(x.errors);
        root.put("skipped", new LinkedHashMap<>(x.skipped));
        root.put("errors", errs);

        StringBuilder sb = new StringBuilder();
        Json.write(sb, root, 0);
        sb.append('\n');
        File out = new File(args[1]);
        if (out.getAbsoluteFile().getParentFile() != null) out.getAbsoluteFile().getParentFile().mkdirs();
        Files.write(out.toPath(), sb.toString().getBytes(StandardCharsets.UTF_8));
        System.out.println("wrote " + out + ": " + x.classes.size() + " classes, " + serverMethods.size()
                + " MageServer methods, " + callbacks.size() + " callback methods, " + x.errors.size() + " errors");
        for (Map.Entry<String, String> e : x.errors.entrySet()) {
            System.out.println("  error: " + e.getKey() + ": " + e.getValue());
        }
    }

    // ------------------------------------------------------------------ roots

    private List<Map<String, Object>> mageServer() throws Exception {
        Class<?> ms = Class.forName("mage.interfaces.MageServer", false, loader);
        Method[] methods = ms.getMethods();
        Arrays.sort(methods, Comparator.comparing(Method::getName).thenComparing(m -> Arrays.toString(m.getParameterTypes())));
        List<Map<String, Object>> out = new ArrayList<>();
        for (Method m : methods) {
            if (Modifier.isStatic(m.getModifiers())) continue;
            Map<String, Object> mm = new LinkedHashMap<>();
            mm.put("name", m.getName());
            List<Object> params = new ArrayList<>();
            Type[] gp = m.getGenericParameterTypes();
            Class<?>[] pp = m.getParameterTypes();
            for (int i = 0; i < pp.length; i++) {
                Map<String, Object> p = new LinkedHashMap<>();
                p.put("type", pp[i].getName());
                p.put("generic", gp[i].getTypeName());
                params.add(p);
                visitType(gp[i]);
            }
            mm.put("params", params);
            mm.put("returns", m.getReturnType().getName());
            mm.put("returnsGeneric", m.getGenericReturnType().getTypeName());
            visitType(m.getGenericReturnType());
            List<Object> th = new ArrayList<>();
            for (Class<?> e : m.getExceptionTypes()) {
                th.add(e.getName());
                enqueue(e.getName());
            }
            mm.put("throws", th);
            out.add(mm);
        }
        // Keep declaration-ish order stable: sorted by name then signature (reflection order is unspecified).
        return out;
    }

    private List<Map<String, Object>> callbackMethods() throws Exception {
        Class<?> cbm = Class.forName("mage.interfaces.callback.ClientCallbackMethod", false, loader);
        List<Map<String, Object>> out = new ArrayList<>();
        Map<String, String[]> declared = enumArgsFromSourceOrder(cbm);
        for (Field f : cbm.getDeclaredFields()) {
            if (!f.isEnumConstant()) continue;
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("name", f.getName());
            String[] a = declared.get(f.getName());
            m.put("type", a == null ? null : a[0]);
            m.put("code", a == null ? null : a[1]);
            m.put("dataClass", CALLBACK_DATA.get(f.getName()));
            out.add(m);
        }
        return out;
    }

    /**
     * Read the (type, code) constructor arguments of each ClientCallbackMethod constant. This requires
     * initialising the enum class; failures are tolerated (values become null).
     */
    private Map<String, String[]> enumArgsFromSourceOrder(Class<?> cbm) {
        Map<String, String[]> out = new HashMap<>();
        try {
            Class<?> init = Class.forName(cbm.getName(), true, loader);
            Field type = init.getDeclaredField("type");
            Field code = init.getDeclaredField("code");
            type.setAccessible(true);
            code.setAccessible(true);
            for (Object c : init.getEnumConstants()) {
                Object t = type.get(c);
                Object k = code.get(c);
                out.put(((Enum<?>) c).name(), new String[]{t == null ? null : ((Enum<?>) t).name(), k == null ? null : k.toString()});
            }
        } catch (Throwable t) {
            errors.put("mage.interfaces.callback.ClientCallbackMethod#args", t.toString());
        }
        return out;
    }

    // ------------------------------------------------------------------ closure

    private void enqueue(String name) {
        if (name == null || seen.contains(name)) return;
        seen.add(name);
        queue.add(name);
    }

    private void visitType(Type t) {
        if (t instanceof Class<?> c) {
            while (c.isArray()) c = c.getComponentType();
            if (!c.isPrimitive()) enqueue(c.getName());
        } else if (t instanceof ParameterizedType p) {
            visitType(p.getRawType());
            for (Type a : p.getActualTypeArguments()) visitType(a);
        } else if (t instanceof GenericArrayType g) {
            visitType(g.getGenericComponentType());
        } else if (t instanceof WildcardType w) {
            for (Type b : w.getUpperBounds()) visitType(b);
            for (Type b : w.getLowerBounds()) visitType(b);
        } else if (t instanceof TypeVariable<?> v) {
            // bounds of type variables are usually Object / interfaces; skip to avoid noise
        }
    }

    private void drain() {
        while (!queue.isEmpty()) {
            String name = queue.poll();
            try {
                process(name);
            } catch (Throwable t) {
                errors.put(name, t.toString());
            }
        }
    }

    private void process(String name) throws Exception {
        Class<?> c = Class.forName(name, false, loader);
        if (c.isPrimitive()) return;
        if (c.isArray()) {
            processArray(c);
            return;
        }
        if (c.isInterface() || Modifier.isAbstract(c.getModifiers())) expandImplementations(c);
        if (c.isInterface()) {
            skipped.put(name, "interface");
            return;
        }
        if (!Serializable.class.isAssignableFrom(c)) {
            skipped.put(name, "not serializable");
            return;
        }
        // An enum constant with a body (Foo$1) is written as its declaring enum.
        if (c.isEnum() == false && c.getSuperclass() != null && c.getSuperclass().isEnum()) {
            enqueue(c.getSuperclass().getName());
            return;
        }

        ObjectStreamClass osc = ObjectStreamClass.lookupAny(c);
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("name", osc.getName());
        m.put("suid", osc.getSerialVersionUID());

        boolean ext = Externalizable.class.isAssignableFrom(c);
        // Same rule as ObjectStreamClass: java.lang.Enum itself is written with SC_ENUM too.
        boolean isEnum = Enum.class.isAssignableFrom(c);
        boolean hasWO = privateMethod(c, "writeObject", ObjectOutputStream.class);
        boolean hasRO = privateMethod(c, "readObject", ObjectInputStream.class);
        int flags;
        if (isEnum) flags = 0x02 | 0x10;
        else if (ext) flags = 0x04 | 0x08;
        else flags = 0x02 | (hasWO ? 0x01 : 0);
        m.put("flags", flags);

        Class<?> sup = c.getSuperclass();
        String superName = null;
        if (sup != null && Serializable.class.isAssignableFrom(sup)) {
            superName = sup.getName();
            enqueue(superName);
        }
        m.put("super", superName);
        m.put("genericSuper", c.getGenericSuperclass() == null ? null : c.getGenericSuperclass().getTypeName());
        if (c.getGenericSuperclass() != null) visitType(c.getGenericSuperclass());
        m.put("abstract", Modifier.isAbstract(c.getModifiers()));
        m.put("enum", isEnum);
        m.put("externalizable", ext);
        m.put("array", false);

        List<Object> fields = new ArrayList<>();
        for (ObjectStreamField f : osc.getFields()) {
            Map<String, Object> fm = new LinkedHashMap<>();
            fm.put("name", f.getName());
            fm.put("code", String.valueOf(f.getTypeCode()));
            fm.put("sig", f.getTypeString());
            String generic = null;
            try {
                Field df = c.getDeclaredField(f.getName());
                generic = df.getGenericType().getTypeName();
                visitType(df.getGenericType());
            } catch (NoSuchFieldException e) {
                // serialPersistentFields entry without a backing field
                if (f.getType() != null) {
                    generic = f.getType().getName();
                    visitType(f.getType());
                }
            }
            fm.put("generic", generic);
            fields.add(fm);
            if (f.getTypeString() != null && f.getTypeString().startsWith("[")) {
                // record the array class itself (it has its own descriptor on the wire)
                enqueue(f.getTypeString().replace('/', '.'));
            }
        }
        m.put("fields", fields);

        if (isEnum) {
            List<Object> consts = new ArrayList<>();
            for (Field f : c.getDeclaredFields()) {
                if (f.isEnumConstant()) consts.add(f.getName());
            }
            m.put("enumConstants", consts);
        } else {
            m.put("enumConstants", null);
        }
        m.put("hasWriteObject", hasWO);
        m.put("hasReadObject", hasRO);
        m.put("hasWriteReplace", inheritedNoArgMethod(c, "writeReplace"));
        m.put("hasReadResolve", inheritedNoArgMethod(c, "readResolve"));
        classes.put(osc.getName(), m);
    }

    /** Array classes: descriptor name like "[Ljava.lang.String;", their own SUID, no fields. */
    private void processArray(Class<?> c) {
        ObjectStreamClass osc = ObjectStreamClass.lookupAny(c);
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("name", osc.getName());
        m.put("suid", osc.getSerialVersionUID());
        m.put("flags", 0x02);
        m.put("super", null);
        m.put("genericSuper", null);
        m.put("abstract", false);
        m.put("enum", false);
        m.put("externalizable", false);
        m.put("array", true);
        m.put("fields", new ArrayList<>());
        m.put("enumConstants", null);
        m.put("hasWriteObject", false);
        m.put("hasReadObject", false);
        m.put("hasWriteReplace", false);
        m.put("hasReadResolve", false);
        classes.put(osc.getName(), m);
        Class<?> comp = c;
        while (comp.isArray()) comp = comp.getComponentType();
        if (!comp.isPrimitive()) enqueue(comp.getName());
    }

    /**
     * For a mage.* interface/abstract type referenced from a wire field, enqueue its concrete serializable
     * implementations from the same package (or subpackages) in mage-common / mage jars.
     */
    private void expandImplementations(Class<?> c) {
        String n = c.getName();
        if (!n.startsWith("mage.") || NO_IMPL_EXPANSION.contains(n)) return;
        String pkg = c.getPackageName() + ".";
        for (String cand : mageClassIndex) {
            if (!cand.startsWith(pkg) || cand.equals(n)) continue;
            try {
                Class<?> k = Class.forName(cand, false, loader);
                if (k.isInterface() || Modifier.isAbstract(k.getModifiers()) || k.isAnonymousClass()) continue;
                if (!c.isAssignableFrom(k) || !Serializable.class.isAssignableFrom(k)) continue;
                enqueue(cand);
            } catch (Throwable t) {
                // unloadable candidate: ignore (not on the wire)
            }
        }
    }

    private static boolean privateMethod(Class<?> c, String name, Class<?> arg) {
        try {
            Method m = c.getDeclaredMethod(name, arg);
            return Modifier.isPrivate(m.getModifiers()) && !Modifier.isStatic(m.getModifiers());
        } catch (NoSuchMethodException e) {
            return false;
        }
    }

    /** Same lookup rule as ObjectStreamClass.getInheritableMethod (approximately). */
    private static boolean inheritedNoArgMethod(Class<?> c, String name) {
        Class<?> cur = c;
        while (cur != null) {
            try {
                Method m = cur.getDeclaredMethod(name);
                int mods = m.getModifiers();
                if (Modifier.isStatic(mods) || Modifier.isAbstract(mods)) return false;
                if (cur == c || Modifier.isPublic(mods) || Modifier.isProtected(mods)) return true;
                if (Modifier.isPrivate(mods)) return false;
                return Objects.equals(cur.getPackageName(), c.getPackageName()) && cur.getClassLoader() == c.getClassLoader();
            } catch (NoSuchMethodException e) {
                cur = cur.getSuperclass();
            }
        }
        return false;
    }

    // ------------------------------------------------------------------ json

    static final class Json {
        static void write(StringBuilder sb, Object v, int indent) {
            if (v == null) sb.append("null");
            else if (v instanceof String s) str(sb, s);
            else if (v instanceof Boolean || v instanceof Number) sb.append(v);
            else if (v instanceof Map<?, ?> m) {
                if (m.isEmpty()) {
                    sb.append("{}");
                    return;
                }
                boolean compact = indent >= 2; // classes' innards on fewer lines
                sb.append('{');
                boolean first = true;
                for (Map.Entry<?, ?> e : m.entrySet()) {
                    if (!first) sb.append(',');
                    first = false;
                    if (compact) sb.append(' ');
                    else nl(sb, indent + 1);
                    str(sb, e.getKey().toString());
                    sb.append(compact ? ": " : ": ");
                    write(sb, e.getValue(), indent + 1);
                }
                if (compact) sb.append(" }");
                else nl(sb, indent);
                if (!compact) sb.append('}');
            } else if (v instanceof List<?> l) {
                if (l.isEmpty()) {
                    sb.append("[]");
                    return;
                }
                sb.append('[');
                boolean first = true;
                boolean scalar = l.get(0) instanceof String;
                for (Object o : l) {
                    if (!first) sb.append(scalar ? ", " : ",");
                    first = false;
                    if (!scalar) nl(sb, indent + 1);
                    write(sb, o, indent + 1);
                }
                if (!scalar) nl(sb, indent);
                sb.append(']');
            } else str(sb, v.toString());
        }

        static void nl(StringBuilder sb, int indent) {
            sb.append('\n');
            for (int i = 0; i < indent; i++) sb.append("  ");
        }

        static void str(StringBuilder sb, String s) {
            sb.append('"');
            for (int i = 0; i < s.length(); i++) {
                char ch = s.charAt(i);
                switch (ch) {
                    case '"' -> sb.append("\\\"");
                    case '\\' -> sb.append("\\\\");
                    case '\n' -> sb.append("\\n");
                    case '\r' -> sb.append("\\r");
                    case '\t' -> sb.append("\\t");
                    default -> {
                        if (ch < 0x20) sb.append(String.format("\\u%04x", (int) ch));
                        else sb.append(ch);
                    }
                }
            }
            sb.append('"');
        }
    }
}
