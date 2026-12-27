#![allow(dead_code, unused)]
extern crate core;
pub(in crate::a) struct Unit;
pub struct Tuple(pub u8, (crate), #[cfg(x)] String)
where
    String: Clone;
struct Named<'a, T: Clone + 'a, const N: usize = 4>
where
    T: Default,
{
    a: &'a T,

    /// Doc
    pub(crate) longer_name: [u8; N], // trailing
    b: Vec<u8>,
}
enum E {
    A,
    B(u8, u16),
    C {
        x: i32,
        y: i32,
    },
    D = 5,
    #[default]
    F,
}
enum Long {
    Aaaaaaaaaaaaaaaaaaaaaaaa(
        Bbbbbbbbbbbbbbbbbbbbbbbbbbbbb,
        Cccccccccccccccccccccccc,
        Dddddddddd,
    ),
    E,
}
union U {
    a: u8,
    b: f32,
}
type Alias<T> = Result<T, Box<dyn std::error::Error + Send + Sync + 'static>>;
const C: &'static [u8] = &[1, 2, 3];
static mut S: u8 = 0;
pub trait Tr<T>: Clone + Send
where
    T: Copy,
{
    const A: u8;
    type B: Clone + Copy;
    type G<'a>: Iterator<Item = &'a u8>
    where
        Self: 'a;
    fn f(&self);
    fn g(self: Box<Self>) -> u8 {
        1
    }

    async fn h(&mut self, x: u8);
}
impl<T> Tr<T> for Unit
where
    T: Copy,
    Vec<T>: Clone,
{
    const A: u8 = 1;
    fn f(&self) {}
}
impl Unit {}
unsafe impl Send for Unit {}
impl !Sync for Unit {}
extern "C" {
    fn puts(s: *const u8, ...) -> i32;
    static X: u8;
    type Opaque;
}
unsafe extern "C" {
    safe fn a();
    unsafe fn b();
}
pub async unsafe extern "C" fn long_function_name(
    first_argument: usize,
    second_argument: Option<String>,
    third: u8,
) -> Result<(), ()> {
    Ok(())
}
fn generic<A, B>(a: A, b: B) -> impl Fn(A) -> B + 'static
where
    A: Into<B>,
    B: From<A>,
{
    move |_| todo!()
}
const fn empty() {}
fn only_comment() { // here
}
mod inline {
    use super::*;
    fn x() {}
}
mod other_file_that_is_not_followed_here {}
auto trait Auto {}
trait Bounds = Clone + Send;
pub macro m($x:expr) {
    $x + 1
}
