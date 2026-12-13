import subprocess
import os

code = """
fn main() {
    println!("Testing arboard...");
}
"""
with open("crates/engine/tests/cb_test.rs", "w") as f:
    f.write(code)
