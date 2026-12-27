#![feature(everything)]
fn f() {
    let g = gen {
        yield 1;
    };
    let a = async gen move { yield 1 };
    let x = do yeet 1;
    let y = try { a? };
    let c = for<'a> async move |x: &'a u8| -> u8 { *x };
    let s = static || yield;
    if let Some(a) = b
        && a > 1
        && let Some(c) = d
    {}
    let z = core::mem::offset_of!(A, b);
    become f(x);
}
const impl A for B {}
const trait C: [const] D {}
fn g() -> impl [const] A {}
trait T {
    fn a() -> impl Sized
    where
        Self: Sized;
    type A = u8;
}
default impl A for C {
    default fn f() {}
}
static X: &'static u8 = &const { 1 };
fn c(self: &pin mut Self, x: &pin const u8) {}
macro m{($a:expr)=>{$a},($b:ident)=>{$b}}
fn d<const N: usize, T>()
where
    [(); N]:,
    T: ?Sized + for<'a> A<'a>,
{
}
struct D{a:u8=1,b:u8}
