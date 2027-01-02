"""Media Sync (community-apps/media-sync) in the simulator. Every service has to pass the same tests: a new one needs a small
server here that answers as the real one does, and a line in SERVICES."""
import functools
import hashlib
import http.server
import importlib.machinery
import importlib.util
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time
import unittest
import urllib.parse
import urllib.request
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
SDK = ROOT.parent / 'Y2Linux/sdk'
APP = ROOT / 'community-apps/media-sync'
FRAME = b'\xff\xfb\x90\x00' + bytes(413)        # an MP3 frame: 128 kbit/s, 26 ms


def box(name, *parts):
    data = b''.join(parts)
    return struct.pack('>I4s', 8 + len(data), name.encode()) + data


def converted_video(seconds):
    """An MP4 in pieces of 5 seconds, as FFmpeg writes one while it converts."""
    track = box('trak', box('tkhd', bytes(12), struct.pack('>I', 1)), box('mdia', box('mdhd', bytes(12), struct.pack('>II', 1000, 0))))
    pieces = [box('moof', box('traf', box('tfhd', bytes(4), struct.pack('>I', 1)), box('tfdt', b'\1\0\0\0', struct.pack('>Q', at * 1000))))
              + box('mdat', bytes(9000)) for at in range(0, seconds, 5)]
    return box('ftyp', b'isom') + box('moov', track) + b''.join(pieces) + box('mfra', bytes(8))


def module(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    found = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(found)
    return found


def setUpModule():
    global y2app, example
    if not (SDK / 'c/y2phone.c').is_file() or not shutil.which('gcc'):
        raise unittest.SkipTest('needs gcc and Y2Linux beside this folder')
    y2app, example = module('y2app', SDK / 'y2app'), module('music_sync_server', SDK / 'music-sync/server.py')


class Server:
    """What both small servers have in common: a folder of music, and bad days."""
    user, password = 'me', 'secret'

    def __init__(self, folder):
        self.folder, self.asked, self.status, self.refuse_download, self.short, self.slow = folder, [], None, False, False, 0
        self.slow_covers = 0
        self.http = http.server.ThreadingHTTPServer(('127.0.0.1', 0), self.handler())
        self.http.daemon_threads = True
        threading.Thread(target=functools.partial(self.http.serve_forever, 0.02), daemon=True).start()
        self.url = f'http://127.0.0.1:{self.http.server_port}'

    def library(self):
        return example.Library(self.folder)

    def handler(self):
        server = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                url = urllib.parse.urlsplit(self.path)
                query = dict(urllib.parse.parse_qsl(url.query))
                body = self.rfile.read(int(self.headers.get('Content-Length', 0)))
                server.asked.append(url.path)
                if server.status:
                    return self.send_error(server.status)
                return server.answer(self, url.path, query, body)
            do_POST = do_GET

            def give(self, data, kind='application/json', length=True, status=200):
                self.send_response(status)
                self.send_header('Content-Type', kind)
                if length:
                    self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                for start in range(0, len(data), 4096):
                    time.sleep(server.slow)
                    self.wfile.write(data[start:start + 4096])
                self.close_connection = True

            def log_message(self, *_):
                pass
        return Handler

    def converted(self, request):
        """10 seconds of MP3 without a size, or a part of them when the converter stopped."""
        request.give(FRAME * (150 if self.short else 384), 'audio/mpeg', length=False)

    def cover(self, request, key):
        time.sleep(self.slow_covers)
        request.give(self.library().covers[key].read_bytes(), 'image/jpeg')

    def close(self):
        self.http.shutdown()
        self.http.server_close()


class Subsonic(Server):
    type = 'subsonic'

    def account(self):
        return ['me', f'u=me&t={hashlib.md5(b"secretsalt").hexdigest()}&s=salt', '', 'd']

    def answer(self, request, path, query, _):
        library, name = self.library(), path.removeprefix('/rest/').removesuffix('.view')
        say = lambda status='ok', **more: request.give(json.dumps({'subsonic-response': {'status': status, 'type': 'navidrome', **more}}).encode())
        token = hashlib.md5((self.password + query.get('s', '')).encode()).hexdigest()
        if (query.get('u'), query.get('t')) != (self.user, token):
            return say('failed', error={'code': 40, 'message': 'no'})
        albums = [{'id': key, 'name': one['name'], 'artistId': one['song'][0]['artist'],
                   'artist': one['song'][0]['artist'], 'coverArt': one['song'][0].get('coverArt', '')} for key, one in library.albums.items()]
        one = query.get('id')
        songs = [{**song, 'duration': 10, **({'coverArt': f'{song["coverArt"]}-{key}'} if 'coverArt' in song else {})} for key, song in library.songs.items()]
        pick = lambda ids: [song for song in songs if song['id'] in ids]
        if name == 'ping':
            return say()
        if name == 'getPlaylists':
            return say(playlists={'playlist': [{'id': k, 'name': v['name'], 'songCount': len(v['entry'])} for k, v in library.playlists.items()]})
        if name == 'getPlaylist' and one in library.playlists:
            return say(playlist={'entry': pick([song['id'] for song in library.playlists[one]['entry']])})
        if name == 'getStarred2':
            return say(starred2={'song': pick([song['id'] for song in library.starred])})
        if name == 'getArtists':
            return say(artists={'index': [{'name': '#', 'artist': [{'id': a, 'name': a} for a in sorted({a['artistId'] for a in albums})]}]})
        if name == 'getArtist' and any(a['artistId'] == one for a in albums):
            return say(artist={'album': [a for a in albums if a['artistId'] == one]})
        if name in ('getAlbumList2', 'search3'):
            start, size = int(query.get('offset', query.get('albumOffset', 0))), int(query.get('size', query.get('albumCount', 0)))
            found = [a for a in albums if query.get('query', '').lower() in a['name'].lower()][start:start + size]
            return say(**{'albumList2' if name[0] == 'g' else 'searchResult3': {'album': found}})
        if name == 'getAlbum' and one in library.albums:
            return say(album={'song': pick([song['id'] for song in library.albums[one]['song']])})
        if name == 'getCoverArt' and one.split('-')[0] in library.covers:
            return self.cover(request, one.split('-')[0])
        if name == 'stream' and query.get('format') == 'mp3':
            return self.converted(request)
        if name in ('download', 'stream') and one in library.songs:
            if name == 'download' and self.refuse_download:
                return request.give(b'no', 'text/plain', status=403)
            return request.give(library.file(one).read_bytes(), 'audio/flac')
        return say('failed', error={'code': 70, 'message': 'Not found'})


class Jellyfin(Server):
    type, approved, codes = 'jellyfin', False, True

    def __init__(self, folder):
        super().__init__(folder)
        # A small movie; a large one with a sound the player doesn't know; a special and five episodes.
        self.films = [self.film('small', 'Small: One', subtitles=True), self.film('large', 'Large', picture='hevc', sound='dts', kbits=9000)]
        self.episodes = [self.film(f'e{n}', f'Part {n}', Type='Episode', SeriesName='Line', ParentIndexNumber=int(n > 0), IndexNumber=n or 1)
                         for n in range(6)]

    def film(self, key, name, picture='h264', sound='aac', kbits=1200, subtitles=False, **more):
        streams = [{'Type': 'Video', 'Index': 0, 'Codec': picture, 'BitDepth': 8, 'IsInterlaced': False, 'Width': 640, 'Height': 360},
                   {'Type': 'Audio', 'Index': 1, 'Codec': sound}] + [{'Type': 'Subtitle', 'Index': 2, 'IsTextSubtitleStream': True}] * subtitles
        source = {'Id': key, 'Container': 'mov,mp4', 'Size': 50_000, 'Bitrate': kbits * 1000, 'MediaStreams': streams, 'DefaultAudioStreamIndex': 1,
                  **({'DefaultSubtitleStreamIndex': 2} if subtitles else {})}
        return {'Type': 'Movie', 'Id': key, 'Name': name, 'ProductionYear': 2020, 'RunTimeTicks': 60 * 10_000_000, 'ImageTags': {'Primary': 'x'},
                'UserData': {'Played': False}, 'MediaSources': [source], **more}

    def video(self, request, parts, query):
        """What belongs to movies and shows; None when it is for music."""
        say = lambda items: request.give(json.dumps(items).encode())
        everything = {one['Id']: one for one in self.films + self.episodes}
        found = {'Movie': self.films, 'Series': [{'Id': 'line', 'Name': 'Line', 'RecursiveItemCount': 6, 'UserData': {'UnplayedItemCount': 5}}]
                 }.get(query.get('includeItemTypes'))
        if parts == ['Items', 'line']:
            return say({}) or True
        if parts == ['Shows', 'line', 'Episodes']:
            found = self.episodes
        elif 'ids' in query:
            found = [one for one in self.films if one['Id'] == query['ids']]
        if found is not None:
            return say({'Items': found, 'TotalRecordCount': len(found)}) or True
        if len(parts) < 3 or parts[1] not in everything:
            return None
        if parts[-1] == 'Stream.srt':
            request.give(b'1\n00:00:01,000 --> 00:00:02,000\nHello\n', 'application/x-subrip')
        elif parts[-1] == 'stream.mp4':
            request.give(converted_video(30 if self.short else 60), 'video/mp4', length=False)
        elif parts[-1] == 'Primary':
            request.give(b'\xff\xd8 a picture', 'image/jpeg')
        elif parts[-1] == 'Download' and self.refuse_download:
            request.give(b'{}', status=403)
        else:
            request.give((parts[1].encode() * 50_000)[:50_000], 'video/mp4')
        return True

    def account(self):
        return ['me', 'token1', 'member1', 'd']

    def song(self, song):
        return {'Type': 'Audio', 'Id': song['id'], 'Name': song['title'], 'AlbumArtist': song['artist'], 'Album': song['album'],
                'AlbumId': song['albumId'], **({'AlbumPrimaryImageTag': 'x'} if 'coverArt' in song else {}), 'IndexNumber': song.get('track', 0),
                'ParentIndexNumber': song.get('discNumber', 0), 'RunTimeTicks': 10 * 10_000_000,
                'MediaSources': [{'Container': song['suffix'], 'Size': song['size']}]}

    def signed_in(self, request):
        return request.give(json.dumps({'AccessToken': 'token1', 'User': {'Id': 'member1', 'Name': self.user}}).encode())

    def answer(self, request, path, query, body):
        say = lambda items, status=200: request.give(json.dumps(items).encode(), status=status)
        who = request.headers.get('Authorization', '')
        if path == '/System/Info/Public':
            return say({'ProductName': 'Jellyfin Server', 'ServerName': 'Home', 'Version': '12.4.0'})
        if path == '/Users/AuthenticateByName':
            asked = json.loads(body)
            return self.signed_in(request) if asked == {'Username': self.user, 'Pw': self.password} else say({}, 401)
        if path == '/QuickConnect/Initiate':
            return say({'Code': '123456', 'Secret': 'a+b'}) if self.codes else say({}, 401)
        if path == '/QuickConnect/Connect':
            return say({'Authenticated': self.approved and query['secret'] == 'a+b'})
        if path == '/Users/AuthenticateWithQuickConnect':
            return self.signed_in(request) if json.loads(body) == {'Secret': 'a+b'} else say({}, 401)
        if 'Token="token1"' not in who or 'Client="Media Sync"' not in who:
            return say({}, 401)
        library, parts = self.library(), path.strip('/').split('/')
        if self.video(request, parts, query):
            return None
        songs = [self.song(song) for song in library.songs.values()]
        albums = [{'Type': 'MusicAlbum', 'Id': key, 'Name': one['name'], 'by': one['song'][0]['artist'],
                   'AlbumArtist': one['song'][0]['artist'], 'ImageTags': {'Primary': 'x'} if 'coverArt' in one['song'][0] else {}} for key, one in library.albums.items()]
        artists = [{'Id': name, 'Name': name} for name in sorted({one['by'] for one in albums})]
        playlists = [{'Id': key, 'Name': one['name']} for key, one in library.playlists.items()]
        if parts[0] == 'Items' and len(parts) == 2:
            return say({}, 200 if any(parts[1] == one['Id'] for one in albums + artists + playlists) else 404)
        if parts[0] in ('Items', 'Audio') and len(parts) == 3:
            if parts[2] == 'stream.mp3':
                return self.converted(request)
            if parts[2] == 'Download' and self.refuse_download:
                return say({}, 403)
            return request.give(library.file(parts[1]).read_bytes(), 'audio/flac')
        if parts[-1] == 'Primary':
            return self.cover(request, library.albums[parts[1]]['song'][0]['coverArt'])
        kind = query.get('includeItemTypes')
        if path == '/Artists/AlbumArtists':
            found = artists
        elif parts[0] == 'Playlists':
            ids = [song['id'] for song in library.playlists[parts[1]]['entry']]
            found = [song for song in songs if song['Id'] in ids]
        elif kind == 'Playlist':
            found = playlists
        elif kind == 'MusicAlbum':
            found = [] if 'isFavorite' in query else albums
        else:
            starred = [song['id'] for song in library.starred]
            found = [song for song in songs if ('isFavorite' not in query or song['Id'] in starred)
                     and query.get('parentId', song['AlbumId']) == song['AlbumId'] and query.get('albumArtistIds', song['AlbumArtist']) == song['AlbumArtist']]
        found = [one for one in found if query.get('searchTerm', '').lower() in one['Name'].lower()]
        start = int(query['startIndex'])
        return say({'Items': found[start:start + int(query['limit'])], 'TotalRecordCount': len(found)})


SERVICES = {one.type: one for one in (Jellyfin, Subsonic)}


class MediaSyncTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        held = tempfile.TemporaryDirectory()
        cls.addClassCleanup(held.cleanup)
        cls.app, cls.built = Path(held.name) / 'media-sync', Path(held.name) / 'built'
        shutil.copytree(APP, cls.app, ignore=shutil.ignore_patterns('build'))
        # Built once, with the simulator's own checks; the same program for every test.
        compiled = y2app.compile_app

        def compile_once(app, compiler, backend, flags, target, last):
            if not cls.built.exists():
                compiled(app, compiler, backend, flags, cls.built, last)
            shutil.copy(cls.built, target)
        y2app.compile_app = compile_once
        cls.addClassCleanup(setattr, y2app, 'compile_app', compiled)

    def setUp(self):
        held = tempfile.TemporaryDirectory()
        self.addCleanup(held.cleanup)
        self.files, self.home, self.servers = Path(held.name) / 'files', Path(held.name), []
        shutil.rmtree(self.app / 'build', ignore_errors=True)
        self.data = self.app / 'build/sim/data'
        self.data.mkdir(parents=True)
        for name in ('internal', 'sd'):
            (self.files / name).mkdir(parents=True)
        (self.data / 'settings').write_text('sd 0')

    def music(self, name):
        music = self.home / name
        for number, song in enumerate(('Ann/First/01 One.flac', 'Ann/First/02 Two.mp3', 'Bob/Zwölf/03 Drei.ogg', 'Bob/Extra/04 Vier.wav')):
            path = music / song
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(bytes([number + 1]) * (30_000 + number))
        (music / 'Ann/First/cover.jpg').write_bytes(b'\xff\xd8 a cover')
        (music / 'Road.m3u8').write_text('Ann/First/01 One.flac\nBob/Zwölf/03 Drei.ogg\n', encoding='utf-8')
        (music / 'starred.m3u8').write_text('Ann/First/02 Two.mp3\n')
        return music.resolve()

    def add(self, type_, name, chosen=()):
        """A server that is signed in already."""
        server = SERVICES[type_](self.music(name))
        self.addCleanup(server.close)
        number = len(self.servers)
        self.servers.append('\t'.join([str(number), type_, name, name, '-1', server.url, *server.account()]) + '\n')
        (self.data / 'servers').write_text(''.join(self.servers))
        self.choose(number, chosen)
        return server

    def choose(self, number, chosen):
        (self.data / f'chosen-{number}').write_text(''.join(f'{group}\t{one}\t{name}\n' for group, one, name in chosen))

    def run_app(self, script, **more):
        shots = self.app / 'build/shots'
        shutil.rmtree(shots, ignore_errors=True)
        y2app.simulate(self.app, script, shots, self.files, **more)
        return {path.stem: path.read_bytes() for path in shots.glob('*.png')}

    def sync(self, more='', **options):
        # One server that never synced opens its own page first, at Playlists.
        first = self.servers and len(self.servers) == 1 and '\t-1\t' in (self.data / 'servers').read_text()
        self.run_app(('back; wait 150; ' if first else '') + f'select; wait 1500; {more}end', **options)

    def there(self, storage='sd', shelf='App Music'):
        own = self.files / storage / shelf / 'media-sync'
        return {path.relative_to(own).as_posix(): path.read_bytes() for path in own.rglob('*') if path.is_file()}

    def each_service(self):
        for type_ in SERVICES:
            with self.subTest(type_):
                self.setUp()
                yield type_

    ROAD = {'Home/Ann/First/01 One.flac', 'Home/Ann/First/cover.jpg', 'Home/Bob/Zwölf/03 Drei.ogg', 'Home/Playlists/Road.m3u8'}

    def road(self, name='Home'):
        return (0, example.an_id((self.home / name).resolve() / 'Road.m3u8'), 'Road')

    def test_playlists_and_favorites(self):
        for type_ in self.each_service():
            self.music('Home')
            self.add(type_, 'Home', [self.road(), (0, '*favorites*', 'Favorites')])
            self.sync()
            there = self.there()
            self.assertEqual(set(there), self.ROAD | {'Home/Ann/First/02 Two.mp3', 'Home/Playlists/Home Favorites.m3u8'})
            self.assertEqual(there['Home/Playlists/Road.m3u8'].decode(), '../Ann/First/01 One.flac\n../Bob/Zwölf/03 Drei.ogg\n')
            self.assertEqual(there['Home/Ann/First/02 Two.mp3'], (self.home / 'Home/Ann/First/02 Two.mp3').read_bytes())
            self.assertIn('\t3\thttp', (self.data / 'servers').read_text())

    def test_artists_and_albums_and_nothing_twice(self):
        for type_ in self.each_service():
            music = self.music('Home')
            server = self.add(type_, 'Home', [(1, 'Bob', 'Bob'), (2, example.an_id(music / 'Bob/Extra'), 'Extra')])
            self.sync()
            self.assertEqual(set(self.there()), {'Home/Bob/Extra/04 Vier.wav', 'Home/Bob/Zwölf/03 Drei.ogg'})
            (music / 'Bob/Neu').mkdir()
            (music / 'Bob/Neu/01 Neu.flac').write_bytes(b'new' * 9000)
            server.asked.clear()
            self.sync()
            self.assertIn('Home/Bob/Neu/01 Neu.flac', self.there())
            self.assertEqual(sum('ownload' in path for path in server.asked), 1)

    def test_a_server_that_fails_loses_nothing(self):
        """The most important one: neither its own music nor another server's is offered for removal."""
        for type_ in self.each_service():
            self.music('Home'), self.music('Work')
            first = self.add(type_, 'Home', [self.road()])
            self.add('subsonic', 'Work', [self.road('Work')])
            self.sync()
            before = self.there()
            self.assertEqual(len(before), 8)
            for status in (500, 401, 404):
                first.status = status
                # "Remove" would be the second row, if anything asked.
                self.sync('wheel 1; wait 100; select; wait 300; ')
                self.assertEqual(self.there(), before, status)
            first.close()
            self.sync('wheel 1; wait 100; select; wait 300; ')
            self.assertEqual(self.there(), before)

    def test_what_is_not_chosen_goes_only_when_the_owner_says_so(self):
        for type_ in self.each_service():
            music = self.music('Home')
            self.music('Work')
            self.add(type_, 'Home', [self.road()])
            self.add('subsonic', 'Work', [self.road('Work')])
            self.sync()
            self.choose(0, [(2, example.an_id(music / 'Ann/First'), 'First')])
            self.sync('select; wait 800; ')
            self.assertIn('Home/Bob/Zwölf/03 Drei.ogg', self.there())
            self.sync('wheel 1; wait 100; select; wait 800; ')
            there = self.there()
            self.assertEqual({name for name in there if name.startswith('Home')},
                             {'Home/Ann/First/01 One.flac', 'Home/Ann/First/02 Two.mp3', 'Home/Ann/First/cover.jpg'})
            self.assertEqual(len([name for name in there if name.startswith('Work')]), 4)

    def test_what_the_server_has_no_more_is_no_error(self):
        for type_ in self.each_service():
            self.music('Home')
            self.add(type_, 'Home', [self.road(), (2, 'gone', 'Gone'), (1, 'nobody', 'Nobody'), (0, 'lost', 'Lost')])
            self.sync()
            self.assertEqual(set(self.there()), self.ROAD)

    def test_converted_songs_come_whole_or_not_at_all(self):
        for type_ in self.each_service():
            self.music('Home')
            server = self.add(type_, 'Home', [self.road()])
            (self.data / 'settings').write_text('sd 2')
            server.short = True
            self.sync('wait 3000; ')
            self.assertEqual([name for name in self.there() if name.endswith('.mp3')], [])
            server.short = False
            self.sync()
            self.assertEqual({name for name in self.there() if name.endswith('.mp3')}, {'Home/Ann/First/01 One.mp3', 'Home/Bob/Zwölf/03 Drei.mp3'})

    def test_who_may_not_download_gets_the_stream(self):
        for type_ in self.each_service():
            self.music('Home')
            self.add(type_, 'Home', [self.road()]).refuse_download = True
            self.sync()
            self.assertEqual(set(self.there()), self.ROAD)

    def test_stopping_in_the_middle_keeps_whole_songs_alone(self):
        for type_ in self.each_service():
            for way, line in (('back', 'wait 700; back; wait 700; select; wait 200; '), ('end', '')):
                music = self.music('Home')
                server = self.add(type_, 'Home', [self.road()])
                server.slow = 0.3                    # a song takes 2.4 s
                began = time.monotonic()
                self.run_app(f'back; wait 150; select; wait 1200; {line}end')
                self.assertLess(time.monotonic() - began, 9, way)
                for name, data in self.there().items():
                    if name.endswith(('.flac', '.ogg')):
                        self.assertEqual(data, (music / name.removeprefix('Home/')).read_bytes())
                server.slow = 0
                self.assertLess(len(self.there()), 4, way)
                self.servers.clear()
                shutil.rmtree(self.files / 'sd/App Music', ignore_errors=True)

    def test_choosing_on_the_player(self):
        for type_ in self.each_service():
            self.music('Home')
            self.add(type_, 'Home')
            # Albums: the third row after Playlists' two. Its first album on, then off and the second on.
            self.run_app('wheel 2; wait 150; select; wait 400; select; wait 150; wheel 1; wait 100; select; wait 200; end')
            chosen = (self.data / 'chosen-0').read_text().splitlines()
            self.assertEqual([line.split('\t')[0] for line in chosen], ['2', '2'])
            self.run_app('wheel 2; wait 150; select; wait 400; select; wait 200; end')
            self.assertEqual((self.data / 'chosen-0').read_text().splitlines(), chosen[1:])

    def test_covers_never_hold_up_the_wheel(self):
        for type_ in self.each_service():
            self.music('Home')
            self.add(type_, 'Home').slow_covers = 20
            began = time.monotonic()
            self.run_app('wheel 2; wait 150; select; wait 500; wheel 1; wait 100; select; wait 200; end')
            self.assertLess(time.monotonic() - began, 8)
            self.assertEqual((self.data / 'chosen-0').read_text().count('\n'), 1)

    def test_what_is_kept_for_the_start_page(self):
        for type_ in self.each_service():
            music = self.music('Home')
            self.add(type_, 'Home', [(2, example.an_id(music / 'Ann/First'), 'First')])
            shutil.copy(APP / 'icon.png', music / 'Ann/First/cover.jpg')       # a picture that can be read
            self.sync()
            when, size, videos = map(int, (self.data / 'last-0').read_text().split())
            self.assertEqual(videos, 0)
            self.assertLess(abs(time.time() - when), 30)
            self.assertEqual(size, sum(map(len, self.there().values())))
            art = (self.data / 'art-0').read_bytes()
            self.assertEqual(len(art), 3 * 54 * 54 * 4)
            self.assertTrue(any(art[:54 * 54 * 4]) and not any(art[54 * 54 * 4:]))

    def test_trying_again(self):
        for type_ in self.each_service():
            self.music('Home')
            server = self.add(type_, 'Home', [self.road()])
            server.status = 500
            threading.Timer(1.6, setattr, (server, 'status', None)).start()
            self.sync('wait 1500; wheel -1; wait 100; select; wait 1500; ')
            self.assertEqual(set(self.there()), self.ROAD)

    def test_removing_a_server(self):
        for type_ in self.each_service():
            self.music('Home'), self.music('Work')
            self.add(type_, 'Home', [self.road()])
            self.add('subsonic', 'Work', [self.road('Work')])
            self.sync()
            last = 7 if type_ == 'jellyfin' else 5
            self.run_app(f'wheel 1; select; wait 200; wheel {last}; wait 300; select; wait 200; wheel 2; wait 200; select; wait 900; end')
            self.assertEqual({name.split('/')[0] for name in self.there()}, {'Work'})
            self.assertEqual((self.data / 'servers').read_text().count('\n'), 1)
            self.assertEqual((self.data / 'chosen-0').read_text(), '')

    def videos(self):
        return self.there(shelf='App Videos')

    MOVIES = {f'Home/Movies/{name}' for name in ('Small- One (2020).mp4', 'Small- One (2020).srt', 'Small- One (2020).jpg', 'Large (2020).mp4', 'Large (2020).jpg')}

    def part(self, *numbers):
        return {f'Home/Shows/Line/Line S01E{n:02d} Part {n}.{kind}' for n in numbers for kind in ('mp4', 'jpg')}

    def test_movies(self):
        """One comes as it is with its subtitles, one is made to fit, and nothing comes twice."""
        self.music('Home')
        server = self.add('jellyfin', 'Home', [(3, 'small', 'Small: One'), (3, 'large', 'Large'), (3, 'gone', 'Gone')])
        self.sync()
        there = self.videos()
        self.assertEqual(set(there), self.MOVIES)
        self.assertEqual(there['Home/Movies/Small- One (2020).mp4'], (b'small' * 50_000)[:50_000])
        self.assertEqual(there['Home/Movies/Large (2020).mp4'], converted_video(60))
        self.assertEqual((self.data / 'last-0').read_text().split()[1:], [str(sum(map(len, there.values()))), '2'])
        self.assertEqual(self.there(), {})
        server.asked.clear()
        self.sync()
        self.assertEqual([path for path in server.asked if path.startswith('/Videos') or 'Download' in path], [])

    def test_a_converted_video_comes_whole_or_not_at_all(self):
        self.music('Home')
        server = self.add('jellyfin', 'Home', [(3, 'large', 'Large')])
        server.short = True
        self.sync()
        self.assertNotIn('Home/Movies/Large (2020).mp4', self.videos())
        server.short = False
        self.sync()
        self.assertIn('Home/Movies/Large (2020).mp4', self.videos())

    def test_who_may_not_download_gets_the_video_as_a_stream(self):
        self.music('Home')
        self.add('jellyfin', 'Home', [(3, 'small', 'Small: One')]).refuse_download = True
        self.sync()
        self.assertIn('Home/Movies/Small- One (2020).mp4', self.videos())

    def test_the_next_episodes_of_a_show(self):
        self.music('Home')
        server = self.add('jellyfin', 'Home')
        (self.data / 'chosen-0').write_text('4\tline\tLine\t2\n')
        server.episodes[2]['UserData']['Played'] = True      # part 2, and not part 1: they go on after it
        self.sync()
        self.assertEqual(set(self.videos()), self.part(3, 4))
        server.episodes[3]['UserData']['Played'] = True
        self.sync('select; wait 900; ')                      # Keep
        self.assertEqual(set(self.videos()), self.part(3, 4, 5))
        for status in (500, 404):
            server.status = status
            self.sync('wheel 1; wait 100; select; wait 300; ')
            self.assertEqual(set(self.videos()), self.part(3, 4, 5), status)
        server.status = None
        self.sync('wheel 1; wait 100; select; wait 900; ')   # Remove
        self.assertEqual(set(self.videos()), self.part(4, 5))
        (self.data / 'chosen-0').write_text('4\tline\tLine\n')
        self.sync()
        self.assertEqual(set(self.videos()), self.part(1, 2, 3, 4, 5) | {f'Home/Shows/Line/Line S00E01 Part 0.{kind}' for kind in ('mp4', 'jpg')})

    def test_choosing_movies_and_shows_on_the_player(self):
        self.music('Home')
        self.add('jellyfin', 'Home')
        # From Playlists: three down is Movies, four is Shows.
        self.run_app('wheel 3; wait 150; select; wait 500; select; wait 150; back; wait 200; wheel 1; wait 150; select; wait 500; select; wait 200; wheel 1; wait 150; '
                     'select; wait 200; end')
        self.assertEqual((self.data / 'chosen-0').read_text(), '3\tsmall\tSmall: One\n4\tline\tLine\t5\n')
        self.run_app('wheel 4; wait 150; select; wait 500; select; wait 200; wheel 3; wait 150; select; wait 200; end')
        self.assertEqual((self.data / 'chosen-0').read_text(), '3\tsmall\tSmall: One\n')

    def test_cancel_means_cancel(self):
        """Not enough space, and a battery that is almost empty."""
        music = self.music('Home')
        self.add('jellyfin', 'Home', [(2, example.an_id(music / 'Ann/First'), 'First')])
        (music / 'Ann/First/02 Two.mp3').write_bytes(bytes(4 << 20))
        self.sync('select; wait 900; ', card='full')
        self.assertEqual(self.there(), {})
        self.sync('wheel 1; wait 100; select; wait 1500; ', card='full')
        self.assertIn('Home/Ann/First/01 One.flac', self.there())
        shutil.rmtree(self.files / 'sd/App Music')
        self.sync('select; wait 900; ', battery='7')
        self.assertEqual(self.there(), {})
        self.sync(battery='7+')
        self.assertEqual(len(self.there()), 3)

    def test_a_server_goes_with_its_videos(self):
        self.music('Home')
        self.add('jellyfin', 'Home', [(3, 'small', 'Small: One')])
        self.sync()
        self.run_app('wheel 1; select; wait 200; wheel 7; wait 300; select; wait 200; wheel 2; wait 200; select; wait 900; end')
        self.assertEqual(self.videos(), {})

    def first_start(self, server, kind_row, form, after=''):
        """Add a server through the form on the phone."""
        real, sent = subprocess.run, []

        def run(command, **options):
            if 'Y2_SIM_SCRIPT' not in (options.get('env') or {}):
                return real(command, **options)
            process = subprocess.Popen(command, cwd=options['cwd'], env=options['env'], stderr=subprocess.PIPE, text=True)
            for line in process.stderr:
                if found := re.search(r'on the phone: (\S+)', line):
                    data = urllib.parse.urlencode(form[len(sent)] if len(sent) < len(form) else form[-1]).encode()
                    sent.append(urllib.request.urlopen(found[1], data, timeout=5).read())
            process.stderr.close()
            process.wait()
            return process
        subprocess.run = run
        try:
            # The search of the home network takes two seconds.
            self.run_app(f'wait 2600; {"wheel 1; wait 100; " * kind_row}select; {after}end')
        finally:
            subprocess.run = real
        return sent

    def test_adding_a_subsonic_server_on_the_phone(self):
        server = Subsonic(self.music('Home'))
        self.addCleanup(server.close)
        address = server.url.removeprefix('http://')
        self.first_start(server, 1, [{'f0': address, 'f1': 'me', 'f2': 'wrong'}, {'f0': address, 'f1': 'me', 'f2': 'secret'}],
                         after='wait 1200; select; wait 1200; ')
        saved = (self.data / 'servers').read_text().split('\t')
        self.assertEqual(saved[:8][:7], ['0', 'subsonic', 'Navidrome', 'Navidrome', '-1', server.url, 'me'])
        self.assertNotIn('secret', ''.join(path.read_text() for path in self.data.iterdir()))

    def test_adding_jellyfin(self):
        """Found in the network or by its address, with a code or with a password."""
        for near, codes in ((True, True), (False, True), (True, False)):
            with self.subTest(near=near, codes=codes):
                self.setUp()
                server = Jellyfin(self.music('Home'))
                self.addCleanup(server.close)
                server.approved, server.codes = True, codes
                form = ([] if near else [{'f0': server.url}]) + ([] if codes else [{'f0': 'me', 'f1': 'secret'}])
                with mock.patch.dict(os.environ, {'Y2_SIM_NEARBY': str(self.answering(server.url)) if near else '0'}):
                    self.first_start(server, 0, form, after='wait 4200; ')
                saved = (self.data / 'servers').read_text().split('\t')
                self.assertEqual(saved[1:9], ['jellyfin', 'Home', 'Home', '-1', server.url, 'me', 'token1', 'member1'])

    def answering(self, url):
        """The port where a server answers who it is, as Jellyfin does on 7359."""
        heard = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.addCleanup(heard.close)
        heard.bind(('127.0.0.1', 0))

        def answer():
            while True:
                try:
                    question, who = heard.recvfrom(100)
                except OSError:
                    return
                if question == b'who is JellyfinServer?':
                    heard.sendto(json.dumps({'Address': url, 'Id': 'x', 'Name': 'Home'}).encode(), who)
        threading.Thread(target=answer, daemon=True).start()
        return heard.getsockname()[1]


if __name__ == '__main__':
    unittest.main()
