import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import demo


def video(path, *args):
    subprocess.run([demo.FFMPEG, '-v', 'error', '-cpucount', '1', '-threads', '1', *args,
                    '-threads', '1', '-c:v', 'libx264', '-movflags', '+faststart', path],
                   check=True, timeout=20)


class DemoTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.root = Path(temp.name)
        cls.inputs = [cls.root / name for name in ('before.mp4', 'after.mp4', 'original.mp4')]
        for path, source in zip(cls.inputs, (
            'testsrc2=s=160x120:r=15:d=2,drawbox=x=0:w=12:color=white:t=fill',
            'testsrc2=s=192x108:r=24:d=1,hflip',
            'testsrc2=s=120x160:r=30:d=1.5,vflip',
        )):
            video(path, '-f', 'lavfi', '-i', source)
        cls.demo = cls.root / 'demo.mp4'
        demo.make(*cls.inputs, cls.demo)

    def test_three_recordings_stop_at_shortest_with_aspect_ratio_intact(self):
        demo.check(self.demo)
        frames = subprocess.check_output([
            demo.FFMPEG, '-v', 'error', '-cpucount', '1', '-i', self.demo,
            '-vf', 'scale=96:28:flags=area,format=gray', '-threads', '1', '-f', 'rawvideo', '-'
        ], timeout=20)
        self.assertEqual(len(frames), 96 * 28 * 30)
        self.assertGreater(frames[5 * 96 + 16], 20)
        self.assertLess(frames[5 * 96 + 48], 5)
        self.assertLess(frames[16 * 96 + 66], 5)
        self.assertGreater(frames[16 * 96 + 80], 20)

    def test_missing_input_and_overwriting_an_input(self):
        before, after, original = self.inputs
        contents = before.read_bytes()
        with self.assertRaises(ValueError):
            demo.make(before, after, self.root / 'absent.mp4', self.root / 'bad.mp4')
        with self.assertRaises(ValueError):
            demo.make(before, after, original, before)
        self.assertEqual(before.read_bytes(), contents)

    def test_copied_recording(self):
        before, _, original = self.inputs
        copy = self.root / 'copy.mp4'
        shutil.copyfile(before, copy)
        output = self.root / 'from-copy.mp4'
        with self.assertRaises(ValueError):
            demo.make(before, copy, original, output)
        self.assertFalse(output.exists())

    def test_small_score_change_counts_as_a_difference(self):
        before, _, original = self.inputs
        after = self.root / 'score.mp4'
        video(after, '-i', before, '-vf', 'drawbox=x=4:y=10:w=4:h=4:color=black:t=fill')
        output = self.root / 'score-comparison.mp4'
        demo.make(before, after, original, output)
        demo.check(output)

    def test_missing_label_or_recording(self):
        for name, box in [('title', 'x=512:w=512:h=56:enable=gte(t\\,0.5)'),
                          ('pane', 'x=1024:y=56:w=512:h=384')]:
            with self.subTest(name=name):
                broken = self.root / f'no-{name}.mp4'
                video(broken, '-i', self.demo, '-vf', f'drawbox={box}:color=black:t=fill')
                with self.assertRaises(ValueError):
                    demo.check(broken)

    def test_slight_title_baseline_shift(self):
        shifted = self.root / 'shifted.mp4'
        video(shifted, '-i', self.demo, '-filter_complex',
              '[0:v]split[a][b];[b]crop=1536:52:0:0[strip];[a][strip]overlay=0:4')
        demo.check(shifted)

    def test_frozen_or_duplicated_panes_and_misplaced_title(self):
        cases = {
            'frozen': '[a][b]freezeframes=first=1:last=29:replace=0',
            'duplicate': '[b]crop=512:384:0:56[pane];[a][pane]overlay=512:56',
            'misplaced': '[b]crop=512:56:0:0[title];[a][title]overlay=512:0',
        }
        for name, transform in cases.items():
            with self.subTest(name=name):
                broken = self.root / f'{name}.mp4'
                graph = f'[0:v]split[a][b];{transform}'
                video(broken, '-i', self.demo, '-filter_complex', graph)
                with self.assertRaises(ValueError):
                    demo.check(broken)

    def test_sixty_seconds_passes_but_one_more_frame_fails(self):
        exact = self.root / 'sixty.mp4'
        over = self.root / 'one-more-frame.mp4'
        for path, frames in [(exact, 1800), (over, 1801)]:
            video(path, '-i', self.demo, '-vf', 'scale=768:220,tpad=stop_mode=clone:stop=-1',
                  '-preset', 'ultrafast', '-frames:v', str(frames))
        demo.check(exact)
        with self.assertRaisesRegex(ValueError, '60 seconds'):
            demo.check(over)

    def test_malformed_video(self):
        bad = self.root / 'garbage.mp4'
        bad.write_bytes(b'not a video')
        with self.assertRaises(ValueError):
            demo.check(bad)


if __name__ == '__main__':
    unittest.main()
