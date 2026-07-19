#[path = "support/harness_v1.rs"]
mod harness_v1;

#[path = "adapters/termosaic_0_1_baseline.rs"]
#[allow(dead_code)]
mod termosaic_0_1_baseline;

#[path = "adapters/prepared_kernel.rs"]
mod prepared_kernel;

fn main() {
    if std::env::args_os().nth(1).is_none() {
        return;
    }
    let final_role = std::env::args().any(|argument| argument == "prepared-kernel");
    let result = if final_role {
        harness_v1::entry(&prepared_kernel::PreparedAdapter)
    } else {
        harness_v1::entry(&termosaic_0_1_baseline::BaselineAdapter)
    };
    if let Err(error) = result {
        eprintln!("human-document benchmark failed: {error}");
        std::process::exit(1);
    }
}
