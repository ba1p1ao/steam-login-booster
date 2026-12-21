#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // 提权子任务模式：由非管理员主进程通过 UAC 拉起，执行完立即退出。
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--elevated") {
        if let Some(task_file) = args.get(pos + 1) {
            let code = steam_login_booster_lib::elevated::run_task_file(task_file);
            std::process::exit(code);
        }
    }

    steam_login_booster_lib::run();
}
