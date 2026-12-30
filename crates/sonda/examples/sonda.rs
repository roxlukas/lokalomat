//! Runs the Lokalomat Sonda test on this computer and prints the report as
//! JSON (ADR 0056): `cargo run --release -p lokalomat-sonda-core --example sonda`.

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter("info,wgpu_core=warn,wgpu_hal=warn,naga=warn")
        .with_writer(std::io::stderr)
        .init();
    let report = lokalomat_sonda::run(&|step| eprintln!("step: {step:?}"));
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
