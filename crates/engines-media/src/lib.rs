//! Media engines: whisper.cpp (transcription),
//! stable-diffusion.cpp (images), the Python workers (speech and songs), the
//! media jobs on the shared job queue, the media modes and pipelines. They build on
//! the free `lokalsi-engines` (service, installer, scheduler, queue, llama.cpp).

pub mod audio;
pub mod automation;
mod image_maker;
pub mod media;
pub mod media_modes;
pub mod pipeline;
pub mod python;
pub mod sdcpp;
pub mod whisper;
