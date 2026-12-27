fn f() {
    let (a, ref b, ref mut c, mut d, _, ..) = x;
    let [first, .., last] = y;
    let [a @ .., b] = z;
    match v {
        S {
            a, b: B { c, .. }, ..
        } => 1,
        &(a, b) => 2,
        x @ 1..=5 => 3,
        -1 => 4,
        "s" | 'c' => 5,
        (A | B, C) => 6,
        box x => 7,
        p::<T>::Q => 8,
    }
    match long {
        Pattern::FirstAlternative(..)
        | Pattern::SecondAlternative { .. }
        | Pattern::ThirdAlternative(_)
        | Pattern::Fourth => {}
        _ => (),
    }
    let a: &'static mut dyn Fn(u8, &str) -> Option<u8>;
    let b: *const [u8; 4];
    let c: fn(u8) -> !;
    let d: for<'a> fn(&'a u8) -> &'a u8;
    let e: impl Trait + ?Sized;
    let f: <T as Trait>::Assoc<'a, u8>;
    let g: (u8,);
    let h: Foo<{ N + 1 }, -1, "x">;
    let i: Box<dyn for<'a> Fn(&'a u8) + Send>;
    let j: unsafe extern "C" fn(x: u8, ...);
    let k: HashMap<
        SomeVeryLongKeyTypeName<WithParameters>,
        SomeVeryLongValueTypeName<WithMore, Parameters>,
    > = x;
}
fn never(x: !) -> impl Sized + use<'a, T> {}
