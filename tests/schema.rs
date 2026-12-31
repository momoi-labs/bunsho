#[test]
fn auth_migration_is_makamis_schema_verbatim() {
    let copy = include_str!("../migrations/0001_makami_auth.sql");
    assert_eq!(copy, makami::postgres::SCHEMA_SQL);
}
