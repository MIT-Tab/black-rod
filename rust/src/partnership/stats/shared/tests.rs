use super::*;

#[test]
fn accepts_django_memcached_pickles() {
    let expected = Uuid::parse_str("95130f94-fb3a-41aa-87f4-e18f33208401").unwrap();
    let django_uuid = hex::decode("80059531000000000000008c0475756964948c04555549449493942981947d948c03696e74948a11018420338fe1f487aa413afb940f13950073622e").unwrap();
    assert_eq!(uuid_value(&django_uuid), Some(expected));
    assert_eq!(uuid_value(&uuid_pickle(expected)), Some(expected));
    let django_safe_string = hex::decode("8005953c000000000000008c17646a616e676f2e7574696c732e73616665737472696e67948c0a53616665537472696e679493948c0b3c623e746573743c2f623e94859481942e").unwrap();
    assert_eq!(
        fragment(PICKLE, django_safe_string).as_deref(),
        Some("<b>test</b>")
    );
    assert_eq!(
        fragment(TEXT, b"<b>test</b>".to_vec()).as_deref(),
        Some("<b>test</b>")
    );
}
