//! Records what single programs play, instead of a whole device.

use std::{
    mem::ManuallyDrop,
    sync::mpsc::{Sender, channel},
    time::Duration,
};

use windows::Win32::{
    Foundation::{E_FAIL, RPC_E_TIMEOUT},
    Media::Audio::*,
    System::{
        Com::{
            BLOB,
            StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0},
        },
        Variant::VT_BLOB,
    },
};
use windows::core::{Error, HRESULT, IUnknown, Interface, Ref, Result, implement};

/// Windows normally answers within a few milliseconds.
const ANSWER_LIMIT: Duration = Duration::from_secs(3);

/// Windows calls this when it is done.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// Prepares to record the program with this process id and the programs it
/// started, or everything except those.
///
/// # Safety
///
/// COM must be running.
pub unsafe fn client(process: u32, only_this: bool) -> Result<IAudioClient> {
    let mode = if only_this {
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
    } else {
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
    };
    let mut wanted = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: process,
                ProcessLoopbackMode: mode,
            },
        },
    };
    // Not dropped, because Windows would try to free `wanted`.
    let argument = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: size_of_val(&wanted) as u32,
                        pBlobData: (&raw mut wanted).cast(),
                    },
                },
                ..Default::default()
            }),
        },
    });

    let (done, finished) = channel();
    let done: IActivateAudioInterfaceCompletionHandler = Done(done).into();
    // SAFETY: `wanted` and `argument` live until this function returns, and
    // Windows copies them during the call. The result is only read once Windows
    // has said that it is there.
    unsafe {
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&raw const *argument),
            &done,
        )?;
        finished
            .recv_timeout(ANSWER_LIMIT)
            .map_err(|_| Error::from(RPC_E_TIMEOUT))?;
        let mut result = HRESULT(0);
        let mut client: Option<IUnknown> = None;
        operation.GetActivateResult(&mut result, &mut client)?;
        result.ok()?;
        client.ok_or_else(|| Error::from(E_FAIL))?.cast()
    }
}
