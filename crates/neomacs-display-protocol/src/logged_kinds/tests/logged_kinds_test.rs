use super::*;

#[test]
fn an_error_is_first_once_for_each_of_its_variants() {
    #[expect(dead_code, reason = "only the variant counts")]
    enum Error {
        Row(u32),
        Column(u32),
    }
    let logged = LoggedKinds::new();
    assert!(logged.is_first(&Error::Row(1)));
    assert!(!logged.is_first(&Error::Row(2)));
    assert!(logged.is_first(&Error::Column(1)));
    assert!(!logged.is_first(&Error::Row(1)));
}
