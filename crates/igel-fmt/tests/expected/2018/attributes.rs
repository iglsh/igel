#![feature(a, b)]
#[derive(Debug, Clone, Copy)]
#[cfg(all(
    feature = "a",
    not(any(windows, target_os = "linux")),
    target_pointer_width = "64",
    debug_assertions
))]
struct S(#[a] u8);
#[doc = "text"]
#[inline(always)]
fn f(#[x] a: u8, #[cfg(b)] c: u8) {
    #![inner]
    #[allow(unused)]
    let x = 1;
    #[cfg(a)]
    {
        b
    }
    #[cfg(c)]
    call();
    match x {
        #[cfg(a)]
        1 => 2,
        #[b]
        _ => 3,
    }
    let s = S {
        #[a]
        b: 1,
        c,
    };
    let t = [
        #[a]
        1,
        2,
    ];
}
#[unsafe(no_mangle)]
pub extern "C" fn g() {}
#[path = "x.rs"]
#[macro_use]
extern crate m;
#[deprecated(
    since = "1.0",
    note = "a very long note that does not fit on a single line of one hundred characters"
)]
enum E {
    #[a]
    A,
    #[doc(hidden)]
    B,
}
