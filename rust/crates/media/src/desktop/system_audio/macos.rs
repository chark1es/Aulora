//! ScreenCaptureKit's sound (macOS 13 and later), under the same permission as
//! the picture and without Aulora's own playback.

use std::{
    ptr,
    sync::{Arc, Mutex},
};

use dispatch2::DispatchQueue;
use objc2::{
    AllocAnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList};
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamOutput, SCStreamOutputType,
};

use super::{CHANNELS, Framer, RATE};
use crate::{
    audio::{AudioSink, device::Broken},
    desktop::screen::macos::{begin, content, display_filter},
    share::{ShareError, SystemAudio, SystemSound},
};

pub(in crate::desktop) fn support() -> SystemAudio {
    if objc2::available!(macos = 13.0) {
        SystemAudio::WithoutCall
    } else {
        SystemAudio::Unsupported
    }
}

struct OutputIvars {
    framer: Arc<Mutex<Option<Framer>>>,
    broken: Broken,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Drop` isn't
    // implemented.
    #[unsafe(super(NSObject))]
    #[name = "AuloraSystemAudioOutput"]
    #[ivars = OutputIvars]
    struct Output;

    // SAFETY: the protocol asks for nothing that NSObject doesn't have.
    unsafe impl NSObjectProtocol for Output {}

    // SAFETY: the method has the signature that the protocol declares.
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn stream_did_output(
            &self,
            _stream: &SCStream,
            buffer: &CMSampleBuffer,
            kind: SCStreamOutputType,
        ) {
            if kind == SCStreamOutputType::Audio
                && let Some(samples) = samples(buffer)
                && let Some(framer) = lock(&self.ivars().framer).as_mut()
            {
                framer.write(samples.into_iter());
            }
        }
    }

    // SAFETY: the method has the signature that the protocol declares.
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stream_did_stop(&self, _stream: &SCStream, _error: &NSError) {
            self.ivars().broken.set();
        }
    }
);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

struct Running {
    stream: Retained<SCStream>,
    output: Retained<Output>,
}
// SAFETY: SCStream may be used from any thread, and the output's only state is
// behind a mutex.
unsafe impl Send for Running {}

impl Drop for Running {
    fn drop(&mut self) {
        lock(&self.output.ivars().framer).take();
        // SAFETY: the stream is live. Nobody needs the answer.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}

pub(in crate::desktop) fn start(sink: Arc<dyn AudioSink>) -> Result<SystemSound, ShareError> {
    if support() == SystemAudio::Unsupported {
        return Err(ShareError::Failed("macOS 13 or later is needed".into()));
    }
    let content = content()?;
    // The sound is the system's, whichever screen is asked.
    // SAFETY: a property getter on a snapshot.
    let display = unsafe { content.displays() }
        .firstObject()
        .ok_or(ShareError::Gone)?;
    // SAFETY: plain property setters on a new object.
    let configuration = unsafe {
        let configuration = SCStreamConfiguration::new();
        configuration.setCapturesAudio(true);
        configuration.setExcludesCurrentProcessAudio(true);
        configuration.setSampleRate(RATE as isize);
        configuration.setChannelCount(CHANNELS as isize);
        // A picture is always made, so make it tiny.
        configuration.setWidth(2);
        configuration.setHeight(2);
        configuration
    };
    let broken = Broken::default();
    let output = Output::alloc().set_ivars(OutputIvars {
        framer: Arc::new(Mutex::new(Some(Framer::new(sink)))),
        broken: broken.clone(),
    });
    // SAFETY: NSObject's designated initialiser.
    let output: Retained<Output> = unsafe { msg_send![super(output), init] };
    // SAFETY: all arguments are live, and `Running` keeps the output, which the
    // stream doesn't retain.
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &display_filter(&display),
            &configuration,
            Some(ProtocolObject::from_ref(&*output)),
        )
    };
    let queue = DispatchQueue::new("dev.spwnd.aulora.system-audio", None);
    // SAFETY: as above.
    unsafe {
        stream.addStreamOutput_type_sampleHandlerQueue_error(
            ProtocolObject::from_ref(&*output),
            SCStreamOutputType::Audio,
            Some(&queue),
        )
    }
    .map_err(|error| ShareError::Failed(error.localizedDescription().to_string()))?;
    let running = Running { stream, output };
    begin(&running.stream)?;
    Ok(SystemSound {
        kind: SystemAudio::WithoutCall,
        broken,
        keep: Box::new(running),
    })
}

/// Interleaves a buffer of 32-bit float sound, however it is laid out.
fn samples(buffer: &CMSampleBuffer) -> Option<Vec<f32>> {
    let mut needed = 0;
    // SAFETY: the first call only asks for the size.
    unsafe {
        buffer.audio_buffer_list_with_retained_block_buffer(
            &mut needed,
            ptr::null_mut(),
            0,
            None,
            None,
            0,
            ptr::null_mut(),
        );
    }
    if needed < size_of::<AudioBufferList>() {
        return None;
    }
    // Words, so that the list and its pointers are aligned.
    let mut storage = vec![0_u64; needed.div_ceil(8)];
    let list = storage.as_mut_ptr().cast::<AudioBufferList>();
    // SAFETY: `list` has room for `needed` bytes.
    let status = unsafe {
        buffer.audio_buffer_list_with_retained_block_buffer(
            &mut needed,
            list,
            needed,
            None,
            None,
            0,
            ptr::null_mut(),
        )
    };
    if status != 0 {
        return None;
    }
    // SAFETY: the call above filled the list, whose buffers live as long as the
    // sample buffer that lent them.
    let channels: Vec<&[f32]> = unsafe {
        let count = (*list).mNumberBuffers as usize;
        let first = ptr::addr_of!((*list).mBuffers).cast::<AudioBuffer>();
        std::slice::from_raw_parts(first, count)
            .iter()
            .filter(|buffer| !buffer.mData.is_null())
            .map(|buffer| {
                std::slice::from_raw_parts(
                    buffer.mData.cast::<f32>(),
                    buffer.mDataByteSize as usize / 4,
                )
            })
            .collect()
    };
    match channels[..] {
        // Interleaved already.
        [both] => Some(both.to_vec()),
        [left, right, ..] => Some(
            left.iter()
                .zip(right)
                .flat_map(|(left, right)| [*left, *right])
                .collect(),
        ),
        [] => None,
    }
}
