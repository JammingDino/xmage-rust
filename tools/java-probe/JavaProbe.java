// Headless stock-XMage client (uses the real mage-common SessionImpl), for
// capturing traffic and for chatting against a Rust server/client in tests.
//
//   javac -cp "<server>/lib/*" -d out JavaProbe.java
//   java  -cp "out;<server>/lib/*" JavaProbe <host> <port> <user> [say <text>] [listen <seconds>]
//
// Prints one line per event, prefixed "PROBE", so scripts can grep them.
import mage.interfaces.MageClient;
import mage.interfaces.callback.ClientCallback;
import mage.players.net.UserData;
import mage.remote.Connection;
import mage.remote.SessionImpl;
import mage.utils.MageVersion;
import mage.view.ChatMessage;
import mage.view.RoomUsersView;
import mage.view.TableView;

import java.util.*;

public class JavaProbe implements MageClient {
    private static final MageVersion VERSION = new MageVersion(JavaProbe.class);

    @Override public MageVersion getVersion() { return VERSION; }
    @Override public void connected(String message) { out("connected " + message); }
    @Override public void disconnected(boolean askToReconnect, boolean keep) { out("disconnected"); }
    @Override public void showMessage(String message) { out("message " + message); }
    @Override public void showError(String message) { out("error " + message); }
    @Override public void onNewConnection() { out("new-connection"); }

    @Override
    public void onCallback(ClientCallback callback) {
        try {
            callback.decompressData();
        } catch (Throwable ignored) {
        }
        Object data = callback.getData();
        if (data instanceof ChatMessage) {
            ChatMessage m = (ChatMessage) data;
            out("callback " + callback.getMethod() + " chat=" + callback.getObjectId() + " from=" + m.getUsername() + " text=" + m.getMessage());
        } else {
            out("callback " + callback.getMethod() + " obj=" + callback.getObjectId() + " data=" + (data == null ? "null" : data.getClass().getName()));
        }
    }

    static void out(String s) {
        System.out.println("PROBE " + s);
        System.out.flush();
    }

    public static void main(String[] args) throws Exception {
        String host = args[0];
        int port = Integer.parseInt(args[1]);
        String user = args[2];
        List<String> say = new ArrayList<>();
        int listen = 3;
        for (int i = 3; i + 1 < args.length; i += 2) {
            if (args[i].equals("say")) say.add(args[i + 1]);
            if (args[i].equals("listen")) listen = Integer.parseInt(args[i + 1]);
        }

        JavaProbe probe = new JavaProbe();
        SessionImpl session = new SessionImpl(probe);
        Connection c = new Connection();
        c.setHost(host);
        c.setPort(port);
        c.setUsername(user);
        c.setPassword("");
        c.setProxyType(Connection.ProxyType.NONE);
        c.setUserData(UserData.getDefaultUserDataView());
        out("version " + VERSION);
        boolean ok = session.connectStart(c);
        out("connectStart " + ok + " lastError=" + session.getLastError());
        if (!ok) {
            System.exit(2);
        }
        UUID room = session.getMainRoomId();
        out("mainRoom " + room);
        Collection<RoomUsersView> users = session.getRoomUsers(room);
        for (RoomUsersView ruv : users) {
            out("roomUsers users=" + ruv.getUsersView().size() + " numberActiveGames=" + ruv.getNumberActiveGames());
        }
        Collection<TableView> tables = session.getTables(room);
        out("tables " + (tables == null ? "null" : tables.size()));
        Optional<UUID> chat = session.getRoomChatId(room);
        out("roomChat " + chat.orElse(null));
        if (chat.isPresent()) {
            out("joinChat " + session.joinChat(chat.get()));
            for (String s : say) {
                out("send " + session.sendChatMessage(chat.get(), s));
            }
        }
        Thread.sleep(listen * 1000L);
        session.connectStop(false, false);
        out("done");
        System.exit(0);
    }
}
