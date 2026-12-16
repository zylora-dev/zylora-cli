import base64
import ctypes
import glob
import importlib
import os
import tempfile
import urllib.request

MAX_AUDIO_BYTES = 25 * 1024 * 1024


def _load_cuda_libraries() -> None:
    """faster-whisper needs cuBLAS and cuDNN, which the pip packages ship outside the loader path."""
    for name in ("nvidia.cublas", "nvidia.cudnn"):
        directory = os.path.join(list(importlib.import_module(name).__path__)[0], "lib")
        pending = sorted(glob.glob(os.path.join(directory, "*.so*")))
        for _ in range(2):  # a second pass picks up libraries that depend on later ones
            for library in list(pending):
                try:
                    ctypes.CDLL(library, mode=ctypes.RTLD_GLOBAL)
                    pending.remove(library)
                except OSError:
                    pass


_load_cuda_libraries()

from faster_whisper import WhisperModel  # noqa: E402

# Loaded once per VM, during the cold start.
MODEL = WhisperModel("{{model}}", device="cuda", compute_type="float16")


def _read_audio(audio_url: str | None, audio_base64: str | None) -> bytes:
    if audio_base64:
        data = base64.b64decode(audio_base64, validate=True)
    elif audio_url and audio_url.startswith(("https://", "http://")):
        with urllib.request.urlopen(audio_url, timeout=60) as response:
            data = response.read(MAX_AUDIO_BYTES + 1)
    else:
        raise ValueError("Send audio_url (http or https) or audio_base64.")
    if len(data) > MAX_AUDIO_BYTES:
        raise ValueError("Audio is larger than 25 MB.")
    return data


def handler(
    audio_url: str | None = None,
    audio_base64: str | None = None,
    language: str | None = None,
) -> dict:
    with tempfile.NamedTemporaryFile() as audio:
        audio.write(_read_audio(audio_url, audio_base64))
        audio.flush()
        segments, info = MODEL.transcribe(audio.name, language=language)
        parts = [
            {"start": round(s.start, 2), "end": round(s.end, 2), "text": s.text.strip()}
            for s in segments
        ]
    return {
        "text": " ".join(p["text"] for p in parts),
        "language": info.language,
        "duration_seconds": round(info.duration, 2),
        "segments": parts,
    }
