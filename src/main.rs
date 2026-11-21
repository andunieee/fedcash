use freya::prelude::{
    LaunchConfig,
    WindowConfig,
    launch,
};

fn main() {
    env_logger::init();
    launch(
        LaunchConfig::new().with_window(
            WindowConfig::new(fedcash::app)
                .with_title("Fedcash")
                .with_size(1000., 760.),
        ),
    )
}
