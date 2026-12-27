//! Crate doc
#![allow(x)] // why

// Leading

/* block */
/// Doc
/**  Block doc */
fn f(/* no arguments */) {
    // first
    let x = 1; // trailing
               // odd indentation

    call(
        a, // first
        b, /* second */
        c,
    );
    /* multi
        line
    */
    let s = S {
        // open
        a: 1, // one
        // before b
        b: 2,
        // last
    };
    match x {
        // arms
        // before
        1 => 2, // after
        /* c */ _ => 3,
        // end
    }
    if a { // yes
    }
    // before else
    else { /* no */
    }
    x
        // about the method
        .method();
    // last
}
// between

enum E {
    // enum
    A, // a
    // before b
    B,
}
// end of file
