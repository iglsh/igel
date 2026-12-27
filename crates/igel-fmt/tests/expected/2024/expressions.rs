fn main() {
    let x = 1 + 2 * 3 - (4 / 5);
    let y = &mut x;
    let z = !x as u8 as usize;
    let Some(a) = b else {
        return;
    };
    let Some(aaaaaaaaaaaaaaaaaaaaaaaa) =
        bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.cccccccccccccccccccc()
    else {
        return Err(());
    };
    if a {
        b
    } else if let Some(c) = d
        && e
    {
        f
    } else {
        g
    }
    let v = if a { 1 } else { 2 };
    match x {
        0 => 1,
        1 | 2 => 2,
        3..=5 if y => {
            call();
        }
        _ => unreachable!(),
    }
    'outer: loop {
        break 'outer 5;
    }
    while let Some(x) = it.next() {
        continue;
    }
    for (i, x) in y.iter().enumerate() {}
    let s = S {
        a,
        b: 1,
        ..Default::default()
    };
    let long = Struct {
        first_field_name: some_function(1, 2),
        second_field_name: other_function(3),
        third: 4,
    };
    let c = |x| x + 1;
    let c = move |x: u8, y| -> u8 { x + y };
    let c = async move { x.await? };
    let c = async |x| x;
    let r = (1..2, ..3, 4.., ..=5, ..);
    let t = (1,);
    let a = [0; 10];
    let a = [1, 2, 3];
    let chain = items
        .iter()
        .filter(|x| x.is_some())
        .map(|x| x.unwrap().long_method_name())
        .collect::<Vec<_>>();
    some.object
        .method_one()
        .method_two(argument_number_one, argument_number_two)?
        .method_three()
        .await;
    let sum = first_operand_with_long_name
        + second_operand_with_long_name * third_operand_with_long_name
        - fourth;
    function_call(
        argument_number_one,
        argument_number_two,
        |closure_argument| {
            body_of_closure(closure_argument);
        },
    );
    function_call_with_a_long_name(
        nested_call(with_an_argument, and_another_argument),
        third_argument_here,
    );
    x = 5;
    x += 1;
    *p = -1;
    unsafe { f() };
    const { g() };
    let f = 1.0e10f32 + 0xFFu8 as f32 + 1_000.;
    let s = "a\
   b";
    let c = '\u{1F600}';
    let b = b"x\0";
    let c = c"str";
    let r = r#"raw"#;
    let vec = vec![1, 2, 3];
    println!("{} {}", a, b);
    assert!(x == y, "message {}", z);
    yield_like();
    return;
}
fn tail() -> u8 {
    let x = 1;
    x
}
