//! AniNest 云服务账号（ADR 0012）：设置页登录，状态不过期；目前只有发弹幕需要登录

use crate::cloud::{self, AccountView, CloudStatus};
use crate::core::AppResult;
use crate::core::host::Host;

pub async fn cloud_status(state: &Host) -> AppResult<CloudStatus> {
    Ok(cloud::status(state).await)
}

pub async fn cloud_register(state: &Host, email: String, password: String, display_name: String) -> AppResult<AccountView> {
    cloud::register(state, &email, &password, &display_name).await
}

pub async fn cloud_login(state: &Host, email: String, password: String) -> AppResult<AccountView> {
    cloud::login(state, &email, &password).await
}

pub async fn cloud_logout(state: &Host) -> AppResult<()> {
    cloud::logout(state).await
}
