macro_rules! rules{($a:expr,$($b:ident),*)=>{let x=$a;$(let $b=x;)*};(@inner $t:tt)=>(call($t));{}=>{}}
macro_rules! odd { (a   b) => { a   b } }
thread_local! {static X:u8=1;}
fn f() {
    foo!(a, b,);
    foo![a, b];
    foo! {a,b}
    custom!(a   =>   b);
    custom! {
          left   as it is
    }
    let x = vec![
        some_long_expression_number_one,
        some_long_expression_number_two,
        some_long_expression_three,
    ];
    let x = vec![1; 100];
    write!(
        f,
        "{} and {} and {}",
        first_long_argument_name, second_long_argument_name, third_long_argument
    )?;
    matches!(x, A | B);
    matches!(x,Some(y)if y>1);
    lazy!(|| {
        a;
        b
    });
    outer!(inner!(a, b), c);
    #[rustfmt::skip]
let m=[1,0,
       0,1];
}
#[rustfmt::skip]
fn  kept( ) { }
#[rustfmt::skip::macros(html)]
fn g() {
    html!(<a   b>);
    html!(a,b);
    other!(a, b);
}
