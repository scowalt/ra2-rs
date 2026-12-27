import argparse
from html.parser import HTMLParser
from http.client import HTTPSConnection, HTTPException
import re
import subprocess
from urllib.parse import urlsplit

import demo


class Media(HTMLParser):
    def __init__(self):
        super().__init__()
        self.videos = []
        self.static = False
        self.explained = False
        self.paragraph = False

    def handle_starttag(self, tag, attrs):
        self.paragraph = tag == 'p'
        attributes = dict(attrs)
        if tag == 'video':
            self.videos.append(attributes.get('src') or '')
        if tag == 'img' and attributes.get('src') and re.match(r'Static comparison: +\S', attributes.get('alt') or ''):
            self.static = True

    def handle_data(self, text):
        if self.paragraph and re.match(r'No comparison: +\S', text):
            self.explained = True
        self.paragraph = False


def check_upload(source):
    url = urlsplit(source)
    hosts = ('private-user-images.githubusercontent.com', 'user-images.githubusercontent.com')
    if url.scheme != 'https' or url.netloc not in hosts:
        raise ValueError('Attach the demo to GitHub with gh pr edit --attach demo.mp4.')
    connection = HTTPSConnection(url.netloc, timeout=20)
    try:
        connection.request('GET', url.path + '?' + url.query)
        with connection.getresponse() as response:
            if response.status != 200:
                raise ValueError(f'GitHub returned HTTP {response.status} for the video. Check the upload.')
            data = response.read(demo.MAX_BYTES)
    finally:
        connection.close()
    demo.check_video(data)


def review(html, files):
    media = Media()
    media.feed(html)
    if media.videos:
        for source in media.videos:
            check_upload(source)
        return f'Videos checked: {len(media.videos)}. Verify the gameplay and timing in all three recordings.'
    if not any(path.startswith(('src/', 'crates/', 'assets/', 'config/')) for path in files):
        return 'No game files or videos to compare.'
    if media.static:
        return 'Review the labeled comparison image for the static result.'
    if media.explained:
        return 'Review why the change cannot be compared with the original game.'
    raise ValueError(
        'Attach a gameplay comparison. Run python3 tools/ci/demo.py make before.mp4 after.mp4 original.mp4 demo.mp4. '
        'See AGENTS.md for static results and changes that cannot be compared.'
    )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='Check the videos GitHub displays on a pull request.')
    parser.add_argument('number', type=int)
    pr = 'repos/{owner}/{repo}/pulls/' + str(parser.parse_args().number)
    html = subprocess.check_output([
        'gh', 'api', pr, '-H', 'Accept: application/vnd.github.html+json', '--jq', '.body_html // ""',
    ], text=True)
    files = subprocess.check_output(['gh', 'api', pr + '/files', '--paginate', '--jq', '.[].filename'], text=True)
    try:
        print(review(html, files.splitlines()))
    except (OSError, HTTPException):
        raise SystemExit('Could not read the GitHub demo. Check the upload and retry.') from None
    except ValueError as error:
        raise SystemExit(str(error)) from None
