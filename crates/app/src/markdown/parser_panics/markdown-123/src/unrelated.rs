//! A panic from a directory named like a parser package, which is not the
//! parser: the filter must let it through.

pub(super) fn unrelated_panic() {
    panic!("unrelated panic inside a similarly named directory");
}
