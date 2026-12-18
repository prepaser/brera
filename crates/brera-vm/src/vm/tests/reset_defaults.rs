use super::*;

#[test]
fn reset_data_preserves_initialized_string_suffixes_and_resets_other_arrays() {
    let mut runtime = vm("#DIMS TEXT, 3 = \"seed\"\n\
         #DIMS PLAIN, 2\n\
         #DIM NUMBERS, 2 = 1, 2\n\
         @SYSTEM_TITLE\n\
         RETURN\n");
    let text = runtime.variable_ids["TEXT"];
    let plain = runtime.variable_ids["PLAIN"];
    let numbers = runtime.variable_ids["NUMBERS"];
    runtime.set_internal(text, vec![2], Value::String("kept"));
    runtime.set_internal(plain, vec![1], Value::String("changed"));
    runtime.set_internal(numbers, vec![1], Value::Int(9));

    runtime.reset_data_variables().unwrap();

    assert_eq!(runtime.get(text, &[0]), &Value::String("seed"));
    assert_eq!(runtime.get(text, &[2]), &Value::String("kept"));
    assert_eq!(runtime.get(plain, &[1]), &Value::String(""));
    assert_eq!(runtime.get(numbers, &[0]), &Value::Int(1));
    assert_eq!(runtime.get(numbers, &[1]), &Value::Int(2));
}

#[test]
fn reset_data_preserves_initialized_string_suffix_from_sparse_storage() {
    let mut runtime = vm("#DIMS LARGE, 4 = \"seed\"\n\
         @SYSTEM_TITLE\n\
         RETURN\n");
    let large = runtime.variable_ids["LARGE"];
    runtime.set_internal(large, vec![3], Value::String("kept"));

    let mut snapshot = runtime.snapshot();
    let dense = snapshot.dense_variables[large as usize]
        .take()
        .expect("small initialized array starts dense");
    snapshot
        .indexed_variables
        .extend(dense.into_iter().enumerate().filter_map(|(index, value)| {
            (value != Value::String(String::new())).then_some(IndexedValue {
                variable: large,
                indices: vec![index as i64],
                value,
            })
        }));
    let mut runtime = Vm::restore(runtime.program.clone(), snapshot).expect("restore sparse array");
    assert!(runtime.data.dense_variables[large as usize].is_none());

    runtime.reset_data_variables().unwrap();

    assert_eq!(runtime.get(large, &[0]), &Value::String("seed"));
    assert_eq!(runtime.get(large, &[3]), &Value::String("kept"));
}

#[test]
fn global_save_contains_only_savedata_variables() {
    let mut runtime = vm("#DIM GLOBAL NOSAVE, 1\n\
         #DIM GLOBAL SAVEDATA SAVE, 1\n\
         @SYSTEM_TITLE\n\
         RETURN\n");
    let nosave = runtime.variable_ids["NOSAVE"];
    let save = runtime.variable_ids["SAVE"];
    runtime.set_internal(nosave, vec![0], Value::Int(42));
    runtime.set_internal(save, vec![0], Value::Int(43));

    let document = runtime.global_document().unwrap();

    assert!(document.variables.iter().any(|entry| entry.key == "SAVE"));
    assert!(!document.variables.iter().any(|entry| entry.key == "NOSAVE"));
}
