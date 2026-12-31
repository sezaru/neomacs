use super::*;
use crate::tagged::collection_reads::allocation_tests::measured;

#[test]
fn the_type_of_a_vector_is_read_in_place() {
    let numbers = Value::vector(vec![Value::fixnum(0); 1000]);
    let spec = Value::vector(vec![Value::symbol(FONT_SPEC_TAG), Value::fixnum(1)]);
    let entity = Value::vector(vec![Value::keyword(FONT_ENTITY_TAG)]);
    let types = || [numbers, spec, entity].map(|value| font_value_type_symbol(&value));
    types();
    let (types, (allocations, _)) = measured(types);
    assert_eq!(types, [None, Some(FONT_SPEC_TAG), Some(FONT_ENTITY_TAG)]);
    assert_eq!(allocations, 0);
}
