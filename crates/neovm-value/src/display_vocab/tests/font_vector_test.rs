use super::*;
use crate::tagged::collection_reads::allocation_tests::measured;

#[test]
fn the_type_of_a_font_is_read_in_place() {
    let numbers = Value::vector(vec![Value::fixnum(0); 1000]);
    let spec = Value::make_empty_font_spec();
    let entity = Value::make_empty_font_entity();
    let types = || [numbers, spec, entity].map(|value| font_value_type_symbol(&value));
    types();
    let (types, (allocations, _)) = measured(types);
    assert_eq!(types, [None, Some(FONT_SPEC_TAG), Some(FONT_ENTITY_TAG)]);
    assert_eq!(allocations, 0);
}
