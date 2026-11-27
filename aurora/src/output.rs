//! Звуковой выход.
//!
//! На первом этапе используется общий `src/output.rs`: cpal → ALSA → PulseAudio.
//! На устройстве это работает через модуль `pulse` из `alsa-plugins`, а токен
//! зависимостей RPM исключает `libasound` из проверки. Если Sailjail не пустит
//! ALSA, этот файл заменится на прямой `libpulse`-бэкенд без правок `player.rs`
//! (у `Sink` нет привязки к потоку cpal).

#[path = "../../src/output.rs"]
mod common;

pub use common::*;
