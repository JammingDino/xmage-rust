//! Round-trip tests for generated wire types.

use crate::mage::view::{ChatMessage, ChatMessage_MessageColor, ChatMessage_MessageType, RoomUsersView, TableView};
use crate::registry;
use javaser::{FromJava, ToJava, Value};

/// ToJava -> bytes (Java serialization) -> Value -> FromJava.
fn roundtrip<T: FromJava + ToJava + PartialEq + std::fmt::Debug>(x: &T) -> T {
    let reg = registry();
    let v = x.to_java(reg);
    let direct = T::from_java(&v).expect("from_java (in-memory)");
    assert_eq!(&direct, x, "in-memory round trip");
    let bytes = javaser::to_bytes(&v).expect("serialize");
    let back: Value = javaser::from_bytes(&bytes).expect("deserialize");
    T::from_java(&back).expect("from_java (from bytes)")
}

#[test]
fn registry_has_all_classes() {
    let reg = registry();
    for n in [
        "mage.view.TableView",
        "mage.view.RoomUsersView",
        "mage.view.ChatMessage",
        "mage.view.CardsView",
        "mage.interfaces.callback.ClientCallback",
        "org.jboss.remoting.InvocationRequest",
        "java.util.HashMap",
        "[Ljava.lang.String;",
    ] {
        assert!(reg.get(n).is_some(), "missing {n}");
    }
    // superclass linkage
    let cv = reg.get("mage.view.PermanentView").unwrap();
    assert_eq!(cv.super_class.as_ref().unwrap().name, "mage.view.CardView");
}

#[test]
fn roundtrip_defaults() {
    assert_eq!(roundtrip(&TableView::default()), TableView::default());
    assert_eq!(roundtrip(&RoomUsersView::default()), RoomUsersView::default());
    assert_eq!(roundtrip(&ChatMessage::default()), ChatMessage::default());
}

#[test]
fn roundtrip_populated() {
    let msg = ChatMessage {
        username: "alice".into(),
        message: "hello".into(),
        time: javaser::JDate(1_700_000_000_000),
        turn_info: String::new(),
        color: Some(ChatMessage_MessageColor::BLUE),
        message_type: Some(ChatMessage_MessageType::TALK),
        sound_to_play: None,
    };
    assert_eq!(roundtrip(&msg), msg);

    let mut t = TableView::default();
    t.table_id = uuid::Uuid::from_u128(0x1234_5678_9abc_def0_1122_3344_5566_7788);
    t.table_name = "My table".into();
    t.controller_name = "bob".into();
    t.is_tournament = true;
    assert_eq!(roundtrip(&t), t);
}

fn samples() -> Vec<(&'static str, Value)> {
    use crate::mage::constants::SubType;
    use crate::mage::interfaces::ServerState;
    use crate::mage::players::PlayerType;
    use crate::mage::util::SubTypes;
    use crate::mage::view::{CardView, CardsView, GameView};
    use crate::mage::MageException;
    let reg = registry();
    let id = uuid::Uuid::from_u128(0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);
    let mut table = TableView::default();
    table.table_id = id;
    table.table_name = "My table".into();
    let msg = ChatMessage {
        username: "alice".into(),
        message: "hello".into(),
        time: javaser::JDate(1_700_000_000_000),
        color: Some(ChatMessage_MessageColor::BLUE),
        message_type: Some(ChatMessage_MessageType::TALK),
        ..Default::default()
    };
    let state = ServerState {
        deck_types: vec!["Constructed - Standard".into()],
        draft_cubes: vec![],
        player_types: vec![PlayerType::HUMAN, PlayerType::COMPUTER_MAD],
        cards_content_version: 42,
        ..Default::default()
    };
    let mut card = CardView::default();
    card.id = id;
    card.name = "Grizzly Bears".into();
    let cards = CardsView { entries: javaser::JMap(vec![(id, card.clone())]) };
    let subtypes = SubTypes { items: vec![SubType::BEAR, SubType::ELF], ..Default::default() };
    let exc = MageException { detail_message: "boom".into(), ..Default::default() };
    vec![
        ("chat", msg.to_java(reg)),
        ("table", table.to_java(reg)),
        ("room_users", RoomUsersView::default().to_java(reg)),
        ("server_state", state.to_java(reg)),
        ("card", card.to_java(reg)),
        ("cards", cards.to_java(reg)),
        ("subtypes", subtypes.to_java(reg)),
        ("exception", exc.to_java(reg)),
        ("game", GameView::default().to_java(reg)),
    ]
}

/// Interop check with real Java: `XMAGE_PROTO_DUMP=<dir> cargo test -p xmage-proto dump_samples`
/// writes `<name>.ser`; `tools/schema-extract/check.cmd <dir>` reads them with the server jars.
#[test]
fn dump_samples() {
    let Ok(dir) = std::env::var("XMAGE_PROTO_DUMP") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    for (name, v) in samples() {
        std::fs::write(format!("{dir}/{name}.ser"), javaser::to_bytes(&v).unwrap()).unwrap();
    }
}

/// Reads `<name>.java.ser` files written back by the Java checker and decodes them.
#[test]
fn read_java_samples() {
    use crate::mage::util::SubTypes;
    use crate::mage::view::CardsView;
    let Ok(dir) = std::env::var("XMAGE_PROTO_DUMP") else { return };
    let load = |n: &str| -> Option<Value> {
        let b = std::fs::read(format!("{dir}/{n}.java.ser")).ok()?;
        Some(javaser::from_bytes(&b).expect(n))
    };
    if let Some(v) = load("chat") {
        let m = ChatMessage::from_java(&v).unwrap();
        assert_eq!(m.message, "hello");
        assert_eq!(m.color, Some(ChatMessage_MessageColor::BLUE));
    }
    if let Some(v) = load("cards") {
        let c = CardsView::from_java(&v).unwrap();
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries.0[0].1.name, "Grizzly Bears");
    }
    if let Some(v) = load("subtypes") {
        let s = SubTypes::from_java(&v).unwrap();
        assert_eq!(s.items.len(), 2);
    }
    for (name, _) in samples() {
        if let Some(v) = load(name) {
            let ours = samples().into_iter().find(|(n, _)| *n == name).unwrap().1;
            assert_eq!(v.class_name(), ours.class_name(), "{name}");
        }
    }
}

#[test]
fn server_methods_and_callbacks() {
    use crate::server_methods as sm;
    assert_eq!(sm::connect_user::NAME, "connectUser");
    assert_eq!(sm::connect_user::SIGNATURE[4], "mage.utils.MageVersion");
    assert_eq!(sm::room_get_users::SIGNATURE, &["java.util.UUID"]);
    assert!(sm::by_name("chatSendMessage").is_some());
    let cb = crate::callback_methods::by_name("CHATMESSAGE").unwrap();
    assert_eq!(cb.data_class, Some("mage.view.ChatMessage"));
}
