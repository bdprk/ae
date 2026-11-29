// fib.rs -- the Rust twin of fib.ae: the depth comes from argv (default 40),
// because gcc/rustc constant-fold a literal fib(40) call away entirely.
use std::env;

fn fib(n: i64) -> i64 {
    if n < 2 {
        n
    } else {
        fib(n - 1) + fib(n - 2)
    }
}

fn main() {
    let depth: i64 = env::args().nth(1).and_then(|text| text.parse().ok()).unwrap_or(40);
    println!("{}", fib(depth));
}
