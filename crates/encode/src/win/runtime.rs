use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{CoIncrementMTAUsage, CoTaskMemFree},
    },
    core::GUID,
};

use crate::Result;

/// Keeps Media Foundation running. Windows counts starts and stops.
pub struct Runtime;

impl Runtime {
    pub fn start() -> Result<Self> {
        // SAFETY: both calls may be made at any time, from any thread. The
        // first lets every thread use COM, which encoders are built on.
        unsafe {
            CoIncrementMTAUsage()?;
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: matches the MFStartup in `start`.
        let _ = unsafe { MFShutdown() };
    }
}

/// Lists the encoders of a category that can produce `output`, best first.
pub fn find_encoders(
    category: GUID,
    flags: MFT_ENUM_FLAG,
    output: MFT_REGISTER_TYPE_INFO,
) -> Result<Vec<IMFActivate>> {
    let mut list = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows returns an array of `count` objects. Each one is moved
    // out once, and then the array itself is freed as the API asks.
    unsafe {
        MFTEnumEx(category, flags, None, Some(&output), &mut list, &mut count)?;
        let encoders = (0..count as usize)
            .filter_map(|i| list.add(i).read())
            .collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(encoders)
    }
}
