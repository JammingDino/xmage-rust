import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.sql.*;
import java.util.*;
import java.util.zip.GZIPOutputStream;

/**
 * Exports every card printing from XMage's H2 card database (cards.h2.mv.db)
 * into a compact gzip'd TSV index read by the Rust crate xmage-cards.
 *
 * Usage: java -cp h2-1.4.197.jar;. CardsExport <cards.h2.mv.db> <out cards.idx> [--inspect]
 *
 * The database is copied to a fresh temp directory first and opened from there,
 * so the source database is never locked or modified.
 */
public class CardsExport {

    /** Output columns, in order. The header line names them; readers should go by name. */
    static final String[][] COLUMNS = {
            // {output name, CARD column}. Missing columns export as empty.
            // List columns (stored by XMage joined with "@@@") are exported newline-separated.
            {"name", "NAME"},
            {"setCode", "SETCODE"},
            {"cardNumber", "CARDNUMBER"},
            {"className", "CLASSNAME"},
            {"rarity", "RARITY"},
            {"types", "TYPES"},
            {"subtypes", "SUBTYPES"},
            {"supertypes", "SUPERTYPES"},
            {"manaCost", "MANACOSTS"},
            {"manaValue", "MANAVALUE"},
            {"power", "POWER"},
            {"toughness", "TOUGHNESS"},
            {"startingLoyalty", "STARTINGLOYALTY"},
            {"startingDefense", "STARTINGDEFENSE"},
            {"colors", null}, // derived from WHITE/BLUE/BLACK/RED/GREEN as "WUBRG" letters
            {"frameColor", "FRAMECOLOR"},
            {"frameStyle", "FRAMESTYLE"},
            {"variousArt", "VARIOUSART"},
            {"doubleFaced", "DOUBLEFACED"},           // transforming (day/night) card
            {"secondSideName", "SECONDSIDENAME"},
            {"nightCard", "NIGHTCARD"},
            {"meldCard", "MELDCARD"},
            {"meldsToCardName", "MELDSTOCARDNAME"},
            {"flipCard", "FLIPCARD"},
            {"flipCardName", "FLIPCARDNAME"},
            {"splitCard", "SPLITCARD"},
            {"splitCardFuse", "SPLITCARDFUSE"},
            {"splitCardAftermath", "SPLITCARDAFTERMATH"},
            {"splitCardHalf", "SPLITCARDHALF"},
            {"spellOptionCard", "CARDWITHSPELLOPTION"}, // adventure / omen
            {"spellOptionCardName", "SPELLOPTIONCARDNAME"},
            {"modalDoubleFaced", "DOUBLEFACEDCARD"},   // modal double-faced card
            {"modalSecondSideName", "DOUBLEFACEDSECONDSIDENAME"},
            {"extraDeckCard", "ISEXTRADECKCARD"},
            {"rules", "RULES"},
    };
    static final Set<String> LIST_COLUMNS = new HashSet<>(Arrays.asList(
            "TYPES", "SUBTYPES", "SUPERTYPES", "MANACOSTS", "RULES"));

    public static void main(String[] args) throws Exception {
        if (args.length < 2) {
            System.err.println("usage: CardsExport <cards.h2.mv.db> <out cards.idx> [--inspect]");
            System.exit(2);
        }
        Path src = Paths.get(args[0]).toAbsolutePath();
        Path out = Paths.get(args[1]).toAbsolutePath();
        boolean inspect = args.length > 2 && args[2].equals("--inspect");
        if (!Files.isRegularFile(src) || !src.getFileName().toString().endsWith(".mv.db")) {
            System.err.println("not an H2 .mv.db file: " + src);
            System.exit(2);
        }

        Path tmp = Files.createTempDirectory("cards-export");
        try {
            Path copy = tmp.resolve("cards.h2.mv.db");
            Files.copy(src, copy, StandardCopyOption.REPLACE_EXISTING);
            String base = copy.toString().substring(0, copy.toString().length() - ".mv.db".length());
            Class.forName("org.h2.Driver");
            try (Connection c = DriverManager.getConnection("jdbc:h2:file:" + base + ";ACCESS_MODE_DATA=r", "", "")) {
                if (inspect) {
                    inspect(c);
                } else {
                    export(c, out);
                }
            }
        } finally {
            deleteTree(tmp);
        }
    }

    static void inspect(Connection c) throws SQLException {
        DatabaseMetaData md = c.getMetaData();
        try (ResultSet t = md.getTables(null, null, "%", new String[]{"TABLE"})) {
            while (t.next()) {
                String table = t.getString("TABLE_NAME");
                System.out.println("TABLE " + table);
                try (ResultSet col = md.getColumns(null, null, table, "%")) {
                    while (col.next()) {
                        System.out.println("  " + col.getString("COLUMN_NAME") + " " + col.getString("TYPE_NAME"));
                    }
                }
            }
        }
        try (Statement s = c.createStatement();
             ResultSet r = s.executeQuery("SELECT * FROM CARD WHERE NAME='Lightning Bolt' LIMIT 2")) {
            ResultSetMetaData m = r.getMetaData();
            while (r.next()) {
                for (int i = 1; i <= m.getColumnCount(); i++) {
                    System.out.println("  " + m.getColumnName(i) + " = " + r.getString(i));
                }
                System.out.println("  --");
            }
        }
        try (Statement s = c.createStatement();
             ResultSet r = s.executeQuery("SELECT COUNT(*) FROM CARD")) {
            r.next();
            System.out.println("CARD rows: " + r.getLong(1));
        }
    }

    static void export(Connection c, Path out) throws Exception {
        Set<String> have = new HashSet<>();
        try (ResultSet col = c.getMetaData().getColumns(null, null, "CARD", "%")) {
            while (col.next()) {
                have.add(col.getString("COLUMN_NAME").toUpperCase(Locale.ROOT));
            }
        }
        StringBuilder sel = new StringBuilder();
        for (String[] col : COLUMNS) {
            if (col[1] != null && have.contains(col[1])) {
                sel.append(sel.length() == 0 ? "" : ", ").append(col[1]);
            }
        }
        String[] colorCols = {"WHITE", "BLUE", "BLACK", "RED", "GREEN"};
        String colorLetters = "WUBRG";
        for (String cc : colorCols) {
            if (have.contains(cc)) {
                sel.append(", ").append(cc);
            }
        }

        Path parent = out.getParent();
        if (parent != null) {
            Files.createDirectories(parent);
        }
        Path tmpOut = out.resolveSibling(out.getFileName() + ".tmp");
        long rows = 0;
        try (Statement s = c.createStatement();
             ResultSet r = s.executeQuery("SELECT " + sel + " FROM CARD ORDER BY SETCODE, NAME, CARDNUMBER");
             Writer w = new BufferedWriter(new OutputStreamWriter(
                     new GZIPOutputStream(Files.newOutputStream(tmpOut), 1 << 16), StandardCharsets.UTF_8))) {
            w.write("#xmage-cards v1\n");
            StringBuilder hdr = new StringBuilder();
            for (String[] col : COLUMNS) {
                hdr.append(hdr.length() == 0 ? "" : "\t").append(col[0]);
            }
            w.write(hdr.append('\n').toString());

            StringBuilder line = new StringBuilder();
            while (r.next()) {
                line.setLength(0);
                for (int i = 0; i < COLUMNS.length; i++) {
                    String[] col = COLUMNS[i];
                    String v;
                    if (col[1] == null) { // colors
                        StringBuilder cs = new StringBuilder();
                        for (int k = 0; k < colorCols.length; k++) {
                            if (have.contains(colorCols[k]) && r.getBoolean(colorCols[k])) {
                                cs.append(colorLetters.charAt(k));
                            }
                        }
                        v = cs.toString();
                    } else if (!have.contains(col[1])) {
                        v = "";
                    } else {
                        v = r.getString(col[1]);
                        if (v == null) {
                            v = "";
                        }
                        if (LIST_COLUMNS.contains(col[1])) {
                            StringBuilder ls = new StringBuilder();
                            for (String part : v.split("@@@")) {
                                if (!part.isEmpty()) {
                                    ls.append(ls.length() == 0 ? "" : "\n").append(part);
                                }
                            }
                            v = ls.toString();
                        } else if (v.equalsIgnoreCase("false")) {
                            v = "";
                        } else if (v.equalsIgnoreCase("true")) {
                            v = "1";
                        }
                    }
                    if (i > 0) {
                        line.append('\t');
                    }
                    line.append(escape(v));
                }
                line.append('\n');
                w.write(line.toString());
                rows++;
            }
        }
        Files.move(tmpOut, out, StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE);
        System.out.println("wrote " + out + ": " + rows + " printings");
    }

    /** TSV escaping: backslash, tab, CR, LF. */
    static String escape(String v) {
        if (v.indexOf('\\') < 0 && v.indexOf('\t') < 0 && v.indexOf('\n') < 0 && v.indexOf('\r') < 0) {
            return v;
        }
        StringBuilder sb = new StringBuilder(v.length() + 8);
        for (int i = 0; i < v.length(); i++) {
            char ch = v.charAt(i);
            switch (ch) {
                case '\\': sb.append("\\\\"); break;
                case '\t': sb.append("\\t"); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                default: sb.append(ch);
            }
        }
        return sb.toString();
    }

    static void deleteTree(Path p) {
        try {
            if (Files.isDirectory(p)) {
                try (DirectoryStream<Path> ds = Files.newDirectoryStream(p)) {
                    for (Path q : ds) {
                        deleteTree(q);
                    }
                }
            }
            Files.deleteIfExists(p);
        } catch (IOException e) {
            System.err.println("warning: could not delete temp " + p + ": " + e);
        }
    }
}
