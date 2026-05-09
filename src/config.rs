use xsave_common::config::ConfigProfile;

pub use xsave_common::config::RuntimeConfig;

pub struct InstagramProfile;

impl ConfigProfile for InstagramProfile {
    const ENV_PREFIX: &'static str = "INSAVE";
    const CONFIG_FILE: &'static str = "instagram_config.json";
    const CONFIG_PATH_ENV: &'static str = "INSTAGRAM_CONFIG_PATH";
}
