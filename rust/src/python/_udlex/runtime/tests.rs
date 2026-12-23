use super::*;

#[test]
fn lower_entity_fallback_is_enabled_only_for_the_entity_profile() {
    let configured = Options {
        use_entities_lower: true,
        ..Options::default()
    };

    let ordinary = configured.for_call(false, false);
    assert!(!ordinary.use_entities_lower);
    assert!(!ordinary.use_entities);

    let entity = configured.for_call(false, true);
    assert!(entity.use_entities_lower);
    assert!(entity.use_entities);
    assert!(!entity.use_exact);
    assert!(!entity.use_rules);
}
