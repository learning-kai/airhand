fn main() {
    println!("cargo:rerun-if-env-changed=AIRHAND_SERVER");
    println!("cargo:rerun-if-env-changed=AIRHAND_SERVER_FP");
    println!("cargo:rerun-if-env-changed=AIRHAND_SCANDROP_URL");
}
