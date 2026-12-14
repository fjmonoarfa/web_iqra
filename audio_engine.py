"""On-demand + cached TTS audio generator supporting Indonesian Iqra style & Arabic Qari."""

import asyncio
import os
import re
import shutil
import subprocess
import threading

VOICE_MAP = {
    "id_male": "id-ID-ArdiNeural",
    "id_female": "id-ID-GadisNeural",
    "ar_qari": "ar-SA-HamedNeural",
}
DEFAULT_STYLE = "id_male"
DEFAULT_RATE = "-12%"
BASE_AUDIO_DIR = os.path.join(os.path.dirname(__file__), "static", "audio")

_locks: dict[str, threading.Lock] = {}
_locks_guard = threading.Lock()


def _get_lock(key: str) -> threading.Lock:
    with _locks_guard:
        if key not in _locks:
            _locks[key] = threading.Lock()
        return _locks[key]


def normalize_style(style: str | None) -> str:
    if style in VOICE_MAP:
        return style
    return DEFAULT_STYLE


def to_indonesian_phonetic(latin: str) -> str:
    """Format Iqra Latin transliteration into crisp Indonesian Iqra TTS phrasing."""
    if not latin:
        return ""
    text = latin.strip().lower()

    # Handle "a = a" identical examples (read once cleanly)
    if "=" in text:
        parts = [p.strip() for p in text.split("=") if p.strip()]
        if len(parts) == 2 and parts[0] == parts[1]:
            text = parts[0]
        else:
            text = ", ".join(parts)

    # Clean punctuation & pauses
    text = text.replace("○", "").replace("۝", "")
    text = re.sub(r"\.{2,}", ", ", text)
    text = text.replace("-", ", ")
    text = text.replace("(", " ").replace(")", " ")

    # Clean apostrophe for 'Ain so Indonesian TTS doesn't break syllables
    text = re.sub(r"(^|[\s,])'", r"\1", text)
    text = text.replace("'", "")

    # Emphasize long Mad vowels (aa, ii, uu, oo) so short vs long difference is audible
    text = re.sub(r"aa+", "aaa", text)
    text = re.sub(r"ii+", "iii", text)
    text = re.sub(r"uu+", "uuu", text)
    text = re.sub(r"oo+", "ooo", text)

    # Separate space-delimited syllables with commas for crisp putus-putus reading
    tokens = [t.strip(",") for t in re.split(r"\s+", text) if t.strip(",")]
    cleaned = ", ".join(tokens)
    return re.sub(r"(,\s*){2,}", ", ", cleaned).strip(", ")


def audio_cache_path(jilid: int, halaman: int, block_id: str, style: str = DEFAULT_STYLE) -> str:
    safe_style = normalize_style(style)
    safe_block = "".join(ch for ch in block_id if ch.isalnum() or ch in ("-", "_"))
    folder = os.path.join(BASE_AUDIO_DIR, f"j{jilid}")
    os.makedirs(folder, exist_ok=True)
    return os.path.join(folder, f"h{halaman:02d}_{safe_block}_{safe_style}.mp3")


def makhraj_cache_path(idx: int, style: str = DEFAULT_STYLE) -> str:
    safe_style = normalize_style(style)
    folder = os.path.join(BASE_AUDIO_DIR, "makhraj")
    os.makedirs(folder, exist_ok=True)
    return os.path.join(folder, f"letter_{idx:02d}_{safe_style}.mp3")


async def _synthesize_edge_tts(text: str, voice: str, out_path: str) -> None:
    import edge_tts

    communicate = edge_tts.Communicate(text, voice, rate=DEFAULT_RATE)
    await communicate.save(out_path)


def _trim_silence(src_path: str, dst_path: str) -> None:
    """Trim leading and trailing silence using ffmpeg per blueprint spec."""
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        os.replace(src_path, dst_path)
        return
    cmd = [
        ffmpeg,
        "-y",
        "-i",
        src_path,
        "-af",
        "silenceremove=start_periods=1:start_duration=0.02:start_threshold=-45dB,areverse,silenceremove=start_periods=1:start_duration=0.02:start_threshold=-45dB,areverse",
        "-ar",
        "44100",
        "-ac",
        "1",
        "-b:a",
        "64k",
        dst_path,
    ]
    res = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
    if res.returncode == 0 and os.path.exists(dst_path) and os.path.getsize(dst_path) > 200:
        if os.path.exists(src_path):
            os.remove(src_path)
    else:
        os.replace(src_path, dst_path)


def ensure_audio_file(text: str, target_path: str, style: str = DEFAULT_STYLE) -> bool:
    """Ensure target_path exists by synthesizing speech in the chosen style if missing."""
    if os.path.exists(target_path) and os.path.getsize(target_path) > 200:
        return True
    clean_text = (text or "").strip()
    if not clean_text:
        return False

    voice = VOICE_MAP[normalize_style(style)]
    lock = _get_lock(target_path)
    with lock:
        if os.path.exists(target_path) and os.path.getsize(target_path) > 200:
            return True
        raw_tmp = f"{target_path}.raw.mp3"
        trimmed_tmp = f"{target_path}.trim.mp3"
        try:
            asyncio.run(_synthesize_edge_tts(clean_text, voice, raw_tmp))
            if not os.path.exists(raw_tmp) or os.path.getsize(raw_tmp) < 200:
                return False
            _trim_silence(raw_tmp, trimmed_tmp)
            os.replace(trimmed_tmp, target_path)
            return True
        except Exception:
            for p in (raw_tmp, trimmed_tmp):
                if os.path.exists(p):
                    os.remove(p)
            return False
