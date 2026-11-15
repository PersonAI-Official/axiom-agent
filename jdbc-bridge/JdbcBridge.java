import java.io.*;
import java.nio.charset.StandardCharsets;
import java.sql.*;
import java.util.*;

/** Private stdin/stdout JDBC worker. One process owns one connection. */
public final class JdbcBridge {
    private static final Base64.Decoder DEC = Base64.getDecoder();
    private static final Base64.Encoder ENC = Base64.getEncoder();
    private static Connection connection;
    private static String dbType;
    private static String decode(String value) { return new String(DEC.decode(value), StandardCharsets.UTF_8); }
    private static String encode(String value) { return ENC.encodeToString(value.getBytes(StandardCharsets.UTF_8)); }
    private static String safeError(Throwable e) { return encode(e.getClass().getSimpleName() + ": " + e.getMessage()); }
    private static String quoteIdentifier(String value) {
        return "\"" + value.replace("\"", "\"\"") + "\"";
    }

    /** 只转义会破坏 JDBC URL path 的字符，保留中文等非 ASCII 字符原样。 */
    private static String encodePathSegment(String value) {
        StringBuilder out = new StringBuilder(value.length());
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '%': out.append("%25"); break;
                case '?': out.append("%3F"); break;
                case '#': out.append("%23"); break;
                case '/': out.append("%2F"); break;
                case ' ': out.append("%20"); break;
                case '+': out.append("%2B"); break;
                case '&': out.append("%26"); break;
                case '=': out.append("%3D"); break;
                default: out.append(c);
            }
        }
        return out.toString();
    }

    private static String hostForUrl(String host) {
        String trimmed = host.trim();
        if (trimmed.indexOf(':') >= 0 && !trimmed.startsWith("[")) {
            return "[" + trimmed + "]";
        }
        return trimmed;
    }
    private static void loadDriver(String type) throws ClassNotFoundException {
        switch (type) {
            case "oceanbase" -> Class.forName("com.oceanbase.jdbc.Driver");
            case "dameng8" -> Class.forName("dm.jdbc.driver.DmDriver");
            case "kingbase" -> Class.forName("com.kingbase8.Driver");
            case "oracle" -> Class.forName("oracle.jdbc.OracleDriver");
            default -> throw new IllegalArgumentException("Unsupported JDBC type: " + type);
        }
    }

    private static void bind(PreparedStatement statement, String[] fields, int start) throws SQLException {
        for (int i = start; i < fields.length; i++) {
            String value = fields[i];
            int index = i - start + 1;
            if (value.isEmpty() || value.equals("N")) statement.setNull(index, Types.NULL);
            else switch (value.charAt(0)) {
                case 'B' -> statement.setBoolean(index, value.substring(1).equals("1"));
                case 'I' -> statement.setLong(index, Long.parseLong(value.substring(1)));
                case 'F' -> statement.setDouble(index, Double.parseDouble(value.substring(1)));
                case 'X' -> statement.setBytes(index, DEC.decode(value.substring(1)));
                case 'T' -> statement.setString(index, decode(value.substring(1)));
                default -> throw new SQLException("Unsupported JDBC parameter type");
            }
        }
    }

    private static String connect(String[] f) throws Exception {
        String type = f[1], host = decode(f[2]), database = decode(f[4]);
        int port = Integer.parseInt(f[3]);
        String user = decode(f[5]), password = decode(f[6]), identifier = decode(f[9]);
        String url;
        switch (type) {
            case "oceanbase" -> {
                loadDriver(type);
                url = "jdbc:oceanbase://" + host + ":" + port + "/" + database;
            }
            case "dameng8" -> {
                loadDriver(type);
                url = "jdbc:dm://" + host + ":" + port;
            }
            case "kingbase" -> {
                loadDriver(type);
                // KingbaseES V8 默认端口 54321；database 为数据库名，模式由 search_path 指定
                url = "jdbc:kingbase8://" + hostForUrl(host) + ":" + port + "/" + encodePathSegment(database);
            }
            case "oracle" -> {
                loadDriver(type);
                boolean sid = identifier.equals("sid");
                url = sid ? "jdbc:oracle:thin:@" + host + ":" + port + ":" + database
                          : "jdbc:oracle:thin:@//" + host + ":" + port + "/" + database;
            }
            default -> throw new SQLException("Unsupported JDBC type: " + type);
        }
        DriverManager.setLoginTimeout(10);
        Properties properties = new Properties();
        properties.setProperty("user", user);
        properties.setProperty("password", password);
        properties.setProperty("connectTimeout", "10000");
        properties.setProperty("socketTimeout", "30000");
        connection = DriverManager.getConnection(url, properties);
        dbType = type;
        if (type.equals("dameng8") && !database.isBlank()) {
            try (Statement statement = connection.createStatement()) {
                statement.setQueryTimeout(10);
                String schema = database.matches("[A-Za-z_][A-Za-z0-9_]*") ? database
                    : "\"" + database.replace("\"", "\"\"") + "\"";
                statement.execute("SET SCHEMA " + schema);
            }
        }
        if (type.equals("kingbase") && !identifier.isBlank()) {
            // 连接后的默认模式；标识符始终按双引号规则转义，避免大小写折叠/关键字问题。
            // "$user" 是 search_path 的特殊值，保留不转义。
            String schema = identifier.trim();
            try (Statement statement = connection.createStatement()) {
                statement.setQueryTimeout(10);
                String target = schema.equals("$user") ? "$user" : quoteIdentifier(schema);
                statement.execute("SET search_path TO " + target);
            }
        }
        return "OK\tCONNECT";
    }

    private static void ping() throws SQLException {
        try {
            if (connection.isValid(10)) return;
        } catch (SQLFeatureNotSupportedException ignored) { }
        try (Statement statement = connection.createStatement()) {
            statement.setQueryTimeout(10);
            try (ResultSet ignored = statement.executeQuery(dbType.equals("oracle") ? "SELECT 1 FROM DUAL" : "SELECT 1")) {
                if (!ignored.next()) throw new SQLException("JDBC ping returned no rows");
            }
        }
    }

    private static String query(String[] f, PrintWriter out) throws Exception {
        String sql = decode(f[1]);
        int limit = Math.max(1, Math.min(100000, Integer.parseInt(f[2])));
        try (PreparedStatement statement = connection.prepareStatement(sql)) {
            statement.setQueryTimeout(30);
            statement.setMaxRows(limit);
            bind(statement, f, 3);
            try (ResultSet result = statement.executeQuery()) {
                ResultSetMetaData meta = result.getMetaData();
                int columns = meta.getColumnCount();
                List<String> rows = new ArrayList<>();
                while (rows.size() < limit && result.next()) {
                    StringJoiner row = new StringJoiner("\t");
                    for (int i = 1; i <= columns; i++) {
                        Object value = result.getObject(i);
                        if (value == null) row.add("N");
                        else if (value instanceof byte[] bytes) row.add("X" + ENC.encodeToString(bytes));
                        else if (value instanceof Boolean b) row.add("B" + (b ? "1" : "0"));
                        else if (value instanceof Integer || value instanceof Long || value instanceof Short) row.add("I" + value);
                        else if (value instanceof Float || value instanceof Double) row.add("F" + value);
                        else row.add("T" + encode(value.toString()));
                    }
                    rows.add(row.toString());
                }
                StringJoiner names = new StringJoiner(",");
                for (int i = 1; i <= columns; i++) names.add(encode(meta.getColumnLabel(i)));
                out.println("OK\tQUERY\t" + names + "\t" + rows.size());
                for (String row : rows) out.println(row);
                out.flush();
                return null;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        // JDBC drivers may print banners or diagnostics. Keep stdout exclusively
        // for the bridge protocol, as DBX does when opening Dameng connections.
        PrintStream protocol = System.out;
        System.setOut(System.err);
        try (BufferedReader input = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
             PrintWriter output = new PrintWriter(new OutputStreamWriter(protocol, StandardCharsets.UTF_8), true)) {
            String line;
            while ((line = input.readLine()) != null) {
                try {
                    String[] f = line.split("\\t", -1);
                    String response = switch (f[0]) {
                        case "CONNECT" -> connect(f);
                        case "LOAD" -> { loadDriver(f[1]); yield "OK\tLOAD"; }
                        case "PING" -> { ping(); yield "OK\tPING"; }
                        case "QUERY" -> query(f, output);
                        case "EXEC" -> {
                            try (PreparedStatement statement = connection.prepareStatement(decode(f[1]))) {
                                statement.setQueryTimeout(30);
                                bind(statement, f, 2);
                                yield "OK\tEXEC\t" + statement.executeUpdate();
                            }
                        }
                        case "CLOSE" -> { if (connection != null) connection.close(); yield "OK\tCLOSE"; }
                        default -> throw new SQLException("Unknown bridge command");
                    };
                    if (response != null) output.println(response);
                    if (f[0].equals("CLOSE")) break;
                } catch (Exception | LinkageError e) { output.println("ERR\t" + safeError(e)); }
            }
        } finally { if (connection != null) connection.close(); }
    }
}
