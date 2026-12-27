#![cfg(target_os = "linux")]
// Exercise the D-Bus decoder used by AccessKit without a running bus.
use zbus::{
    message::Header,
    zvariant::{LE, Value, serialized::Context, to_bytes},
};

#[test]
fn ignores_extensions_and_preserves_known_fields_and_flags() {
    let fields = vec![(42u8, Value::from(7u32)), (3u8, Value::from("Ping"))];
    let wire = (b'l', 1u8, 0x81u8, 1u8, 0u32, 1u32, fields);
    let bytes = to_bytes(Context::new_dbus(LE, 0), &wire).unwrap();
    let (header, _) = bytes.deserialize::<Header<'_>>().unwrap();
    assert_eq!(header.primary().flags().bits(), 1);
    assert_eq!(header.member().unwrap().as_str(), "Ping");
}

#[test]
fn rejects_reserved_code_and_mistyped_member() {
    for code in [0u8, 3u8] {
        let fields = vec![(code, Value::from(7u32))];
        let wire = (b'l', 1u8, 0u8, 1u8, 0u32, 1u32, fields);
        let bytes = to_bytes(Context::new_dbus(LE, 0), &wire).unwrap();
        assert!(bytes.deserialize::<Header<'_>>().is_err());
    }
}
