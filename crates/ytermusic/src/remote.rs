#[allow(dead_code, unused_variables)]
pub fn spawn_remote_server(
    action_sender: flume::Sender<crate::structures::sound_action::SoundAction>,
    updater_s: flume::Sender<crate::term::ManagerMessage>,
) {
}

#[allow(dead_code)]
pub fn cleanup_control_file() {}

#[allow(dead_code, unused_variables)]
pub fn run_ctl_command(args: &[String]) -> Result<(), String> {
    Err("not implemented yet".to_string())
}
