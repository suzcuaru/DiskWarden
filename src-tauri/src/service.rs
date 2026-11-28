// Общие части для UI и службы: реэкспорт DTO + клиент пайпа.
pub mod dto_reexport {
    pub use crate::dto::{DriveLifeDTO, SmartDTO};
}

#[path = "service/client.rs"]
pub mod client;
