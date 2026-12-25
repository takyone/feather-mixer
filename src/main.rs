mod config;
mod coreaudio;
mod dsp;
mod process;
mod slider;
mod tap_engine;
mod ui;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

fn main() {
    if std::env::args().any(|a| a == "--list") {
        let dev = coreaudio::default_output_device();
        match dev {
            Ok(id) => {
                let name = coreaudio::device_name(id);
                let uid = coreaudio::device_uid(id).unwrap_or_default();
                println!("Output device: {name} ({uid})");
            }
            Err(e) => println!("Output device error: OSStatus {e}"),
        }
        let apps = process::discover_audio_apps();
        println!("Audio apps ({}):", apps.len());
        for app in apps {
            let state = if app.is_playing { "PLAYING" } else { "idle" };
            println!(
                "  [{state:7}] {:24} key={} pid={} objects={:?}",
                app.name, app.key, app.pid, app.process_object_ids
            );
        }
        return;
    }

    let mtm = MainThreadMarker::new().expect("FeatherMixer must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let _controller = ui::FeatherMixerController::new(mtm);
    app.run();
}
