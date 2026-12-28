import argparse
import filecmp
from itertools import combinations
from pathlib import Path
import subprocess
import tempfile

FFMPEG = '/usr/bin/ffmpeg' if Path('/usr/bin/ffmpeg').is_file() else 'ffmpeg'
ROOT = Path(__file__).resolve().parents[2]
FONT = 'assets/fonts/Ubuntu-Light.ttf'
LABELS = ('Before', 'After', 'Original game')
WIDTH, HEIGHT, HEADER = 512, 384, 56
BACKGROUND = '0x101e2c'
MAX_BYTES = 10_000_000
MAX_SECONDS = 60
SAMPLES_PER_SECOND = 3
DOWNSCALE = 4
PANE_WIDTH = WIDTH // DOWNSCALE
FRAME_WIDTH = PANE_WIDTH * len(LABELS)
FRAME_HEIGHT = (HEIGHT + HEADER) // DOWNSCALE
FRAME_SIZE = FRAME_WIDTH * FRAME_HEIGHT
INTERIOR_WIDTH = PANE_WIDTH - 2
TITLE_SIZE = INTERIOR_WIDTH * (HEADER // DOWNSCALE)


def titles():
    return ','.join(
        [f'drawtext=fontfile={FONT}:text={label}:fontsize=32:fontcolor=white:'
         f'x={i * WIDTH + WIDTH // 2}-text_w/2:y=39-ascent'
         for i, label in enumerate(LABELS)] +
        [f'drawbox=x={i * WIDTH - 1}:y=0:w=2:h=ih:color=0x34485a:t=fill'
         for i in range(1, len(LABELS))])


def ffmpeg(*args, data=None, timeout=30):
    if not (ROOT / FONT).is_file():
        raise ValueError(f'Missing demo font {FONT}')
    try:
        result = subprocess.run(
            [FFMPEG, '-v', 'error', '-nostdin', '-xerror', '-cpucount', '1', *args],
            cwd=ROOT, input=data, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL if data is not None else subprocess.PIPE, timeout=timeout)
    except OSError as error:
        raise ValueError(f'Install FFmpeg with drawtext and libx264: {error}') from error
    except subprocess.TimeoutExpired as error:
        raise ValueError('FFmpeg timed out. Use a shorter clip.') from error
    if result.returncode:
        if data is not None:
            raise ValueError('Cannot decode demo. Use demo.py make to create a fast-start H.264 MP4.')
        raise ValueError('FFmpeg failed: ' + result.stderr.decode(errors='replace')[:300].strip())
    return result.stdout


def make(before: Path, after: Path, original: Path, output: Path):
    recordings = (before, after, original)
    inputs = []
    filters = []
    for i, path in enumerate(recordings):
        if not path.is_file():
            raise ValueError(f'Missing {LABELS[i]} recording: {path}')
        if output.exists() and output.samefile(path):
            raise ValueError('Choose an output path different from every recording.')
        if any(filecmp.cmp(path, other, shallow=False) for other in recordings[:i]):
            raise ValueError(f'{LABELS[i]} repeats a recording. Use three distinct clips.')
        inputs.extend(['-protocol_whitelist', 'file', '-threads', '1', '-i', path.absolute()])
        filters.append(
            f'[{i}:v:0]setpts=PTS-STARTPTS,fps=30,'
            f"scale='trunc(min({WIDTH},{HEIGHT}*dar)/2)*2':'trunc(min({HEIGHT},{WIDTH}/dar)/2)*2',"
            f'setsar=1,format=yuv420p,pad={WIDTH}:{HEIGHT}:(ow-iw)/2:(oh-ih)/2[v{i}]')
    filters.append(f'[v0][v1][v2]hstack=inputs=3:shortest=1,'
                   f'pad=iw:ih+{HEADER}:0:{HEADER}:{BACKGROUND},{titles()}[out]')
    with tempfile.TemporaryDirectory(dir=output.absolute().parent) as temp:
        movie = Path(temp) / 'demo.mp4'
        rate = str(int(MAX_BYTES * 8 * 0.9 / MAX_SECONDS))
        for budget in ([], ['-maxrate', rate, '-bufsize', rate]):
            ffmpeg(*inputs, '-filter_complex', ';'.join(filters), '-map', '[out]', '-an',
                   '-c:v', 'libx264', '-threads', '1', '-preset', 'fast', '-crf', '18', *budget,
                   '-pix_fmt', 'yuv420p', '-movflags', '+faststart', '-fs', str(MAX_BYTES),
                   '-t', str(MAX_SECONDS + 1), '-y', movie, timeout=180)
            if movie.stat().st_size < MAX_BYTES:
                break
        check(movie)
        movie.replace(output)


def panes(frame):
    for x in range(1, FRAME_WIDTH, PANE_WIDTH):
        yield b''.join(frame[i:i + INTERIOR_WIDTH] for i in range(x, len(frame), FRAME_WIDTH))


def ink(pane):
    return {i for i, value in enumerate(pane[:TITLE_SIZE]) if value > 85}


def matches(actual, expected):
    overlap = max(len(expected.intersection(i + dy for i in actual))
                  for dy in (-INTERIOR_WIDTH, 0, INTERIOR_WIDTH))
    return overlap >= 0.55 * max(len(expected), len(actual))


def different(left, right):
    changes = [abs(a - b) for a, b in zip(left, right)]
    small_detail = sum(change >= 64 for change in changes) >= 4
    broad_change = sum(change >= 24 for change in changes) >= len(changes) * 0.02
    return small_detail or broad_change


def check(path: Path):
    try:
        if not path.is_file():
            raise ValueError(f'Missing demo: {path}')
        with path.open('rb') as movie:
            data = movie.read(MAX_BYTES)
    except OSError as error:
        raise ValueError(f'Cannot read demo: {error}') from error
    check_video(data)


def check_video(data: bytes):
    if len(data) >= MAX_BYTES:
        raise ValueError('Trim the recordings to keep the demo under 10 MB.')
    raw = ['-threads', '1', '-pix_fmt', 'gray', '-f', 'rawvideo', 'pipe:1']
    limit = MAX_SECONDS * SAMPLES_PER_SECOND
    frames = ffmpeg('-max_alloc', str(32 * 1024 * 1024), '-max_pixels', str(1920 * 1080),
                    '-threads', '1', '-protocol_whitelist', 'pipe', '-f', 'mov',
                    '-codec_whitelist', 'h264', '-i', 'pipe:0', '-map', '0:v:0', '-vf',
                    f'fps={SAMPLES_PER_SECOND}:eof_action=pass,scale={FRAME_WIDTH}:{FRAME_HEIGHT}:flags=area',
                    '-frames:v', str(limit + 1), *raw, data=data)
    if len(frames) < 2 * FRAME_SIZE:
        raise ValueError('Provide a longer video showing motion in all three recordings.')
    if len(frames) > limit * FRAME_SIZE:
        raise ValueError(f'Trim the demo to {MAX_SECONDS} seconds or less.')
    strip = ffmpeg('-f', 'lavfi', '-i', f'color={BACKGROUND}:s={WIDTH * len(LABELS)}x{HEADER}',
                   '-vf', f'{titles()},scale={FRAME_WIDTH}:-1:flags=area', '-frames:v', '1', *raw)
    templates = [ink(pane) for pane in panes(strip)]
    clips = {label: [] for label in LABELS}
    for offset in range(0, len(frames), FRAME_SIZE):
        frame = frames[offset:offset + FRAME_SIZE]
        for label, expected, pane in zip(LABELS, templates, panes(frame)):
            if not matches(ink(pane), expected):
                raise ValueError(f'Missing or misplaced "{label}" title. Rebuild with demo.py make.')
            clips[label].append(pane[TITLE_SIZE:])
    for label, clip in clips.items():
        if not any(different(clip[0], picture) for picture in clip[1:]):
            raise ValueError(f'{label} looks blank or frozen. Show the action in every pane.')
    for (a, left), (b, right) in combinations(clips.items(), 2):
        if not any(different(x, y) for x, y in zip(left, right)):
            raise ValueError(f'{a} and {b} look identical. Use three distinct recordings.')


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest='command', required=True)
    make_parser = commands.add_parser('make', help='Combine three clips aligned at time zero')
    for name in ('before', 'after', 'original', 'output'):
        make_parser.add_argument(name, type=Path)
    commands.add_parser('check', help='Validate a demo MP4').add_argument('path', type=Path)
    args = parser.parse_args()
    try:
        if args.command == 'make':
            make(args.before, args.after, args.original, args.output)
        else:
            check(args.path)
    except (ValueError, OSError) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    main()
