#!/usr/bin/env python3
"""Measure a tiny plan; no network, actual execution checked, no token benchmark."""
import argparse
import pathlib
import shutil
import statistics
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURE = (ROOT / "examples/rust-plan.figlet").read_text()
MAIN = '''
fn main() {
    let result = p_choose(T_Request { f_available: true, f_label: "base".into() });
    println!("{}", result.f_label);
}
'''

def invoke(args, cwd=None, expected=None):
    start = time.perf_counter_ns()
    res = subprocess.run(args, cwd=cwd, capture_output=True, check=True, text=True)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if expected is not None:
        assert res.stdout.strip() == expected, (res.stdout, expected)
    return elapsed, res.stdout

def stats(values):
    return f"median {statistics.median(values):.1f} ms; range {min(values):.1f}–{max(values):.1f} ms"

parser = argparse.ArgumentParser()
parser.add_argument("--rust-script", default=shutil.which("rust-script"))
parser.add_argument("--samples", type=int, default=5)
args = parser.parse_args()
cli = ROOT / "target/debug/figlet"
if not cli.exists():
    raise SystemExit("Run cargo build --locked first.")
with tempfile.TemporaryDirectory(prefix="figlet-rust-bench-") as tmp:
    d = pathlib.Path(tmp)
    (d / "src").mkdir()
    (d / "Cargo.toml").write_text('[package]\nname="figlet-bench"\nversion="0.1.0"\nedition="2024"\n')
    src = d / "src/main.rs"
    plan = d / "plan.figlet"
    native = d / "native"
    script = d / "plan.rs"
    series = {key: [] for key in ["generation", "typecheck", "native_build", "native_run", "native_cached_run", "cargo_build", "cargo_run", "cargo_cached_run"]}
    if args.rust_script:
        series.update({"script_build_run": [], "script_cached_run": []})
    for i in range(args.samples + 1):
        label = f"variant-{i}"
        plan.write_text(FIXTURE.replace("label: input.label", f'label: "{label}"'))
        gen, emitted = invoke([str(cli), "rust", str(plan)])
        source = emitted + MAIN
        src.write_text(source)
        script.write_text(source)
        check, _ = invoke([str(cli), "check-rust", str(plan)])
        build, _ = invoke(["rustc", "--edition=2024", "-o", str(native), str(src)])
        run, _ = invoke([str(native)], expected=label)
        native_cached, _ = invoke([str(native)], expected=label)
        cargo_build, _ = invoke(["cargo", "build", "--quiet", "--offline"], cwd=d)
        cargo_run, _ = invoke([str(d / "target/debug/figlet-bench")], expected=label)
        cargo_cached, _ = invoke([str(d / "target/debug/figlet-bench")], expected=label)
        measurements = dict(generation=gen, typecheck=check, native_build=build, native_run=run, native_cached_run=native_cached, cargo_build=cargo_build, cargo_run=cargo_run, cargo_cached_run=cargo_cached)
        if args.rust_script:
            measurements["script_build_run"], _ = invoke([args.rust_script, "--debug", str(script)], expected=label)
            measurements["script_cached_run"], _ = invoke([args.rust_script, "--debug", str(script)], expected=label)
        if i == 0:
            print("First run: " + ", ".join(f"{k}={v:.1f} ms" for k,v in measurements.items()))
        else:
            for k,v in measurements.items(): series[k].append(v)
    print(f"Changed plan / warm toolchain ({args.samples} distinct semantic changes):")
    for k,v in series.items(): print(k, stats(v))
