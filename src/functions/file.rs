macro_rules! pm {
    () => {
        crate::config::CONFIG.data.lock().unwrap()
    };
}

pub mod net_resource;
pub mod profile;
pub mod template;
