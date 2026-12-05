//! 后端出站 HTTP 客户端的构造策略。

// 与更新器共用 Ring；已初始化时保留现有提供者，避免依赖更新器的启动顺序。
pub fn http_client_builder() -> reqwest::ClientBuilder {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
}

pub(super) fn direct_client_builder() -> reqwest::ClientBuilder {
    http_client_builder().no_proxy()
}

pub(super) fn direct_client() -> reqwest::Client {
    direct_client_builder().build().expect("reqwest client")
}
