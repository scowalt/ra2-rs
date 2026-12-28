import unittest
from unittest.mock import patch

import check_demo


class PullRequestDemos(unittest.TestCase):
    def test_labels_and_summary_image_cannot_replace_a_video(self):
        html = '<img src="summary.png"><h2>Evidence</h2><p>Before, After, Original game</p>'
        with self.assertRaisesRegex(ValueError, 'demo.py make'):
            check_demo.review(html, ['src/gameplay/damage.rs'])

    def test_checks_every_player_even_after_a_static_comparison(self):
        html = '<img src="weight.png" alt="Static comparison: robot mass">'
        html += '<video src="one"></video><video src="two"></video>'
        with patch.object(check_demo, 'check_upload') as upload:
            check_demo.review(html, ['src/battle/mod.rs'])
            self.assertEqual([call.args[0] for call in upload.call_args_list], ['one', 'two'])

    def test_no_video_for_notes_or_static_results(self):
        check_demo.review('', ['AGENTS.md'])
        check_demo.review('<img src="mass.png" alt="Static comparison: Workshop weight">', ['src/garage/mod.rs'])
        with self.assertRaises(ValueError):
            check_demo.review('<img src="summary.png"><p>Static comparison: mass</p>', ['src/garage/mod.rs'])

    def test_non_comparable_work_needs_a_visible_reason(self):
        for html in ['', '<!-- <p>No comparison: iPad picker</p> -->', '<p>No comparison:</p>',
                     '<pre><code>No comparison: This is a sample.</code></pre>']:
            with self.subTest(html=html), self.assertRaises(ValueError):
                check_demo.review(html, ['src/ios.rs'])
        check_demo.review('<p dir="auto">No comparison: The 2003 game had no iPad file picker.</p>', ['src/ios.rs'])
        check_demo.review('<p>No comparison: Only the test harness changed.</p>', ['crates/arena-net/tests/rooms.rs'])

    def test_a_reason_never_excuses_an_incomplete_video(self):
        html = '<p>No comparison: Only the test harness changed.</p><video></video>'
        with self.assertRaisesRegex(ValueError, 'GitHub'):
            check_demo.review(html, ['AGENTS.md'])

    def test_checks_the_uploaded_bytes_not_just_the_player(self):
        html = '<video src="https://private-user-images.githubusercontent.com/demo.mp4"></video>'
        with patch.object(check_demo, 'HTTPSConnection') as connect:
            response = connect.return_value.getresponse.return_value.__enter__.return_value
            response.status = 200
            response.read.return_value = b'not a video'
            with self.assertRaisesRegex(ValueError, 'demo.py make'):
                check_demo.review(html, ['src/battle/mod.rs'])

    def test_does_not_open_a_contributor_supplied_host(self):
        with self.assertRaisesRegex(ValueError, 'GitHub'):
            check_demo.check_upload('https://private-user-images.githubusercontent.com.example.org/file.mp4')


if __name__ == '__main__':
    unittest.main()
