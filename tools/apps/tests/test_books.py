"""Books (community-apps/book-reader): what it reads out of made-up books of every kind, good and damaged, and its pages in
the simulator. Everything runs with the compiler's checks for memory."""
import importlib.machinery
import importlib.util
import io
import os
import random
import shutil
import struct
import subprocess
import tempfile
import unittest
import zipfile
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SDK = ROOT.parent / 'Y2Linux/sdk'
APP = ROOT / 'community-apps/book-reader'

# In place of the app's pages: tells in words what is in each book of the folder "Books".
TELL = r'''
#include "page.h"
#include <stdio.h>
#include <stdlib.h>
static void tell(const chapter *c, const block *b) {
    static const char *const kinds[] = {"text", "heading", "rule", "picture"};
    printf("%s%s%s%s", kinds[b->kind], b->centre ? " centre" : "", b->gap ? " gap" : "", b->indent ? " in" : "");
    if (b->kind == HEADING) printf(" %d", b->level);
    printf(": ");
    for (uint32_t i = b->start; i < b->end; i++) {
        char t = c->text[i];
        if (t == '\n') printf("|"); else if (t == BOLD_ON || t == BOLD_OFF) printf("*"); else if (t == ITALIC_ON || t == ITALIC_OFF) printf("_"); else putchar(t);
    }
    printf("\n");
}
int main(void) {
    y2_program *p = y2_open();
    y2_entry *found;
    int count = y2_list(p, "internal/Books", &found);
    bool quiet = getenv("QUIET");
    type_open();
    for (int i = 0; i < count; i++) {
        char path[600];
        const char *problem;
        snprintf(path, sizeof(path), "internal/Books/%s", found[i].name);
        book *b = book_open(p, path, &problem);
        if (!b) { if (!quiet) printf("problem: %s\n", problem); continue; }
        if (!quiet) printf("title: %s\nauthor: %s\n", b->title, b->author);
        for (int n = 0; n < b->count; n++) {
            chapter c = {0};
            layout l = {0};
            if (!b->format->read(b, n, &c)) { if (!quiet) printf("damaged part\n"); chapter_free(&c); continue; }
            lay_out(&l, &c, b, (area){20, 12, 440, 318}, (taste){.size = n % SIZES, .family = n % 2, .spacing = 1});
            for (int page = 0; page < l.page_count && page < 50; page++) {
                if (page && page_start(&l, page) < page_start(&l, page - 1)) { printf("pages are mixed up\n"); return 1; }
                draw_page(p, &l, &c, b, page);
            }
            if (!quiet) printf("part %d, %d %%\n", n, how_far(b, n, 0, c.size) / 10);
            for (int k = 0; !quiet && k < c.count; k++) tell(&c, &c.blocks[k]);
            for (int k = 0; !quiet && k < b->entries; k++)
                if (b->contents[k].part == n) printf("entry %d at %u: %s\n", b->contents[k].depth, entry_start(&b->contents[k], &c), b->contents[k].title);
            layout_free(&l);
            chapter_free(&c);
        }
        size_t size;
        char *cover = b->format->cover(b, &size);
        int w, h;
        if (cover && picture_size(cover, size, &w, &h) && !quiet) printf("cover: %d x %d\n", w, h);
        free(cover);
        forget_pictures();
        book_close(b);
    }
    free(found);
    y2_close(p);
    return 0;
}
'''


def module(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    found = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(found)
    return found


def setUpModule():
    global y2app, work, teller
    if not (SDK / 'c/y2reborn.c').is_file() or not shutil.which('gcc'):
        raise unittest.SkipTest('needs gcc and Y2Linux beside this folder')
    y2app = module('y2app', SDK / 'y2app')
    work = tempfile.TemporaryDirectory()
    unittest.addModuleCleanup(work.cleanup)
    teller = Path(work.name) / 'teller'
    shutil.copytree(APP, teller, ignore=shutil.ignore_patterns('build', 'main.c', 'library.c', 'reading.c', 'look.c', 'cover.c', 'keep.c'))
    (teller / 'main.c').write_text(TELL)
    y2app.compile_app(teller, 'gcc', 'y2sim.c', ['-g', '-O1', '-fsanitize=address,undefined', '-fno-sanitize-recover=undefined'],
                      teller / 'teller', [])


def png(width, height):
    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))
    rows = b''.join(b'\0' + bytes((x * 3 % 256, y % 256, 90)) * 1 + bytes(3 * (width - 1)) for y in range(height) for x in (y,))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b'')


CONTAINER = '<container><rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>'
NCX = ('<ncx><navMap><navPoint><navLabel><text>One</text></navLabel><content src="text/one.xhtml"/><navPoint><navLabel><text>One &amp; a half'
       '</text></navLabel><content src="text/one.xhtml#half"/></navPoint></navPoint><navPoint><navLabel><text>Two</text></navLabel>'
       '<content src="text/t%77o.xhtml"/></navPoint></navMap></ncx>')
NAV = ('<html xmlns:epub="x"><nav epub:type="landmarks"><ol><li><a href="text/one.xhtml">Start</a></li></ol></nav><nav epub:type="toc"><ol><li>'
       '<a href="text/one.xhtml">One</a><ol><li><a href="text/one.xhtml#half"><span>One &amp; a half</span></a></li></ol></li><li>'
       '<a href="text/two.xhtml">Two</a></li></ol></nav></html>')
ONE = ('<?xml version="1.0"?><html><head><title>no</title><style>p{}</style></head><body><h1>One</h1><p>Hello <i>dear</i> <b>reader</b>,\n  well&nbsp;met.</p>'
       '<p class="mid up">Centred</p><p>&#160;</p><p id="half">After a gap<sup>12</sup></p><img src="../img/a%20b.png" alt=""/><hr/>'
       '<ul><li>dot</li><li>dot<ol><li>first</li><li>second</li></ol></li></ul><p class="gone">never seen</p><script>1 < 2</script></body></html>')
TWO = '<html><body><h2>Two</h2><p>The <span class="lean">end</span>.<br/>\n Really.</p></body></html>'
CSS = '/* x */ @media all { .mid { text-align: center } } p.up, .lean { font-style: italic; } .gone{display:none}'


def epub(nav=True, extra=None, **changed):
    files = {'META-INF/container.xml': CONTAINER, 'OPS/text/one.xhtml': ONE, 'OPS/text/two.xhtml': TWO, 'OPS/style.css': CSS, 'OPS/img/a b.png': png(60, 90),
             'OPS/toc.ncx': NCX, 'OPS/nav.xhtml': NAV}
    files['OPS/book.opf'] = (
        '<package xmlns:dc="d"><metadata><dc:title>A Test &amp; More</dc:title><dc:creator>Ann  Author</dc:creator><dc:creator>Bob</dc:creator>'
        '<meta name="cover" content="pic"/></metadata><manifest><item id="1" href="text/one.xhtml" media-type="application/xhtml+xml"/>'
        '<item id="2" href="text/two.xhtml" media-type="application/xhtml+xml"/><item id="pic" href="img/a%20b.png" media-type="image/png"/>'
        '<item id="css" href="style.css" media-type="text/css"/>'
        + ('<item id="n" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>' if nav else '<item id="n" href="toc.ncx" media-type="application/x-dtbncx+xml"/>')
        + '</manifest><spine><itemref idref="1"/><itemref idref="2"/><itemref idref="missing"/></spine></package>')
    files.update(extra or {})
    files.update(changed)
    out = io.BytesIO()
    with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as packed:
        packed.writestr('mimetype', 'application/epub+zip', zipfile.ZIP_STORED)
        for name, data in files.items():
            packed.writestr(name, data)
    return out.getvalue()


def tell(files, quiet=False):
    """What the app reads in these books, {name: bytes}."""
    with tempfile.TemporaryDirectory() as folder:
        books = Path(folder) / 'internal/Books'
        books.mkdir(parents=True)
        for name, data in files.items():
            (books / name).write_bytes(data if isinstance(data, bytes) else data.encode())
        environment = {**os.environ, 'Y2_SIM_PERMISSIONS': 'files', 'Y2_SIM_FILES': folder, 'Y2_PROGRAM_DATA': folder, 'Y2_SIM_SCRIPT': 'end',
                       'ASAN_OPTIONS': 'detect_leaks=1:hard_rss_limit_mb=1500'}
        if quiet:
            environment['QUIET'] = '1'
        ran = subprocess.run([teller / 'teller'], cwd=teller, env=environment, capture_output=True, timeout=600)
        if ran.returncode:
            raise AssertionError(ran.stderr.decode(errors='replace')[-3000:] + ran.stdout.decode(errors='replace')[-500:])
        return ran.stdout.decode()


class Formats(unittest.TestCase):
    def test_epub(self):
        for nav in (True, False):
            told = tell({'a.epub': epub(nav)}).splitlines()
            half = next(line for line in told if line.endswith('One & a half'))
            self.assertEqual(told[:2], ['title: A Test & More', 'author: Ann Author, Bob'])
            self.assertEqual(told[2:15], [
                'part 0, 0 %', 'heading 1: One', 'text: Hello _dear_ *reader*, well\u00a0met.', 'text centre: _Centred', 'text gap: After a gap¹²',
                'picture: OPS/img/a b.png', 'rule: ', 'text in: • dot', 'text in: • dot', 'text in: 1. first', 'text in: 2. second',
                'entry 0 at 0: One', half])
            self.assertTrue(half.startswith('entry 1 at ') and not half.startswith('entry 1 at 0'), half)
            self.assertEqual(told[16:19], ['heading 2: Two', 'text: The _end_.|Really.', 'entry 0 at 0: Two'])
            self.assertEqual(told[-1], 'cover: 60 x 90')

    def test_protected(self):
        def locked(way):
            return epub(extra={'META-INF/encryption.xml': f'<encryption><EncryptedData><enc:EncryptionMethod Algorithm="{way}"/></EncryptedData></encryption>'})
        self.assertIn('copy protected', tell({'a.epub': locked('http://www.w3.org/2001/04/xmlenc#aes128-cbc')}))
        self.assertIn('title: A Test', tell({'a.epub': locked('http://www.idpf.org/2008/embedding')}))        # only its fonts

    def test_damaged(self):
        good = epub()
        self.assertIn('damaged', tell({'a.epub': b'no archive at all'}))
        self.assertIn('damaged', tell({'a.epub': good[:len(good) // 2]}))
        self.assertIn('no text', tell({'a.txt': b''}))
        self.assertIn('no EPUB', tell({'a.epub': epub(extra={'META-INF/container.xml': '<x/>'})}))

    def test_bomb(self):
        """20 MB of spaces in a few kilobytes: left out, and the rest of the book is there."""
        told = tell({'a.epub': epub(extra={'OPS/text/one.xhtml': b' ' * (20 << 20)})})
        self.assertIn('damaged part', told)
        self.assertIn('heading 2: Two', told)

    def test_text(self):
        wrapped = ('CHAPTER I\n\n' + 'This is a line of an old text that is broken at seventy characters.\nThe next one belongs to it.\n\nA new paragraph.\n\n' * 20
                   + 'CHAPTER II\n\nRoses are red,\nViolets are blue.\n\n')
        told = tell({'old_text.txt': wrapped.replace('\n', '\r\n')}).splitlines()
        self.assertEqual(told[0], 'title: old text')
        self.assertIn('text: This is a line of an old text that is broken at seventy characters. The next one belongs to it.', told)
        self.assertIn('text: Roses are red,|Violets are blue.', told)
        self.assertEqual([line for line in told if line.startswith('entry')], ['entry 0 at 0: CHAPTER I', 'entry 0 at 0: CHAPTER II'])
        self.assertIn('text: Second & last <line>', tell({'a.txt': 'First line\nSecond & last <line>'}))

    def test_encodings(self):
        for data in ('Größe “x”'.encode('cp1252'), 'Größe “x”'.encode('utf-16'), b'\xef\xbb\xbf' + 'Größe “x”'.encode()):
            self.assertIn('text: Größe “x”', tell({'a.txt': data}))
        book = '<?xml version="1.0" encoding="windows-1251"?><FictionBook><body><section><p>Привет</p></section></body></FictionBook>'
        self.assertIn('text: Привет', tell({'a.fb2': book.encode('cp1251')}))

    def test_fb2(self):
        import base64
        book = ('<FictionBook xmlns:l="x"><description><title-info><author><first-name>Leo</first-name><last-name>T.</last-name></author><book-title>War</book-title>'
                '<coverpage><image l:href="#c.png"/></coverpage></title-info></description><body><title><p>War</p></title><section><title><p>Part</p><p>One</p></title>'
                '<epigraph><p>Wise</p></epigraph><p>Text <emphasis>here</emphasis>.</p><image l:href="#c.png"/></section><section><title><p>Part Two</p></title><p>More.</p>'
                f'</section></body><binary id="c.png">{base64.b64encode(png(40, 50)).decode()}</binary></FictionBook>')
        packed = io.BytesIO()
        with zipfile.ZipFile(packed, 'w', zipfile.ZIP_DEFLATED) as out:
            out.writestr('war.fb2', book)
        for name, data in (('a.fb2', book), ('a.fb2.zip', packed.getvalue())):
            told = tell({name: data}).splitlines()
            self.assertEqual(told[:2], ['title: War', 'author: Leo T.'])
            self.assertIn('text gap in: _Wise', told)
            self.assertIn('text: Text _here_.', told)
            self.assertIn('picture: c.png', told)
            self.assertEqual([line.split(': ')[1] for line in told if line.startswith('entry')], ['War Part One', 'Part Two'])
            self.assertEqual(told[-1], 'cover: 40 x 50')

    def test_html(self):
        told = tell({'a.html': '<html><head><title>Old &quot;Page&quot;</title><body><h1>A</h1><p>One<p>Two<h1>B</h1><pre>a  b\n c</pre><p>5 < 6 &amp; x'}).splitlines()
        self.assertEqual(told[0], 'title: Old "Page"')
        for line in ('text: One', 'text: Two', 'text gap: a  b| c', 'text: 5 < 6 & x', 'entry 0 at 0: B'):
            self.assertIn(line, told)

    def test_markdown(self):
        told = tell({'a.md': '---\nx: 1\n---\n# Top\n\nSome *soft* and **loud** `a*b` text with snake_case_name\nand a [link](http://x).\n\n- one\n- two\n\nUnder\n-----\n\n> said\n\n'
                             '```\nif (a)\n  b\n```\n\n***\n'}).splitlines()
        for line in ('heading 1: Top', 'text: Some _soft_ and *loud* a*b text with snake_case_name and a link.', 'text in: • one', 'heading 2: Under', 'text in: said',
                     'text gap: if (a)|  b', 'rule gap: '):
            self.assertIn(line, told)

    def test_random_damage(self):
        """No damage ends the app: every byte of a book comes from outside."""
        dice = random.Random(11)
        plain = io.BytesIO()          # not packed, so that the damage reaches the markup
        with zipfile.ZipFile(io.BytesIO(epub())) as good, zipfile.ZipFile(plain, 'w', zipfile.ZIP_STORED) as out:
            for name in good.namelist():
                out.writestr(name, good.read(name))
        seeds = {'epub': [epub(), plain.getvalue()], 'html': [ONE.encode()], 'md': [b'# A\n\n*b* [c](d) ![e](f)\n\n> - 1. x\n```\ny\n'], 'txt': [b'CHAPTER 1\n\nx y\n\n'],
                 'fb2': [b'<FictionBook><body><section><title><p>A</p></title><p>b</p><binary id="c">QUJD</binary></section></body></FictionBook>']}
        books = {}
        for kind, all_of in seeds.items():
            for n in range(400 if kind == 'epub' else 150):
                data = bytearray(dice.choice(all_of))
                for _ in range(dice.randint(1, 12)):
                    at = dice.randrange(len(data))
                    way = dice.randrange(4)
                    if way == 0:
                        data[at] = dice.randrange(256)
                    elif way == 1:
                        del data[at:at + dice.randint(1, 30)]
                    elif way == 2:
                        data[at:at] = dice.choice((b'<', b'>', b'&', b'"', b'\xf4\xbf', b'\0', b'&#99999999;', b'<p>', b'</', b'(', b'[', b'\xff' * 4)) * dice.choice((1, 1, 90))
                    else:
                        data[at:at] = data[max(0, at - 50):at]
                    data = data or bytearray(b' ')
                books[f'{kind}{n}.{kind}'] = bytes(data)
        tell(books, quiet=True)


class Pages(unittest.TestCase):
    def run_app(self, files, data, script):
        """The app itself; what it saved as "books"."""
        with tempfile.TemporaryDirectory() as shots:
            app = Path(work.name) / 'app'
            if not app.exists():
                shutil.copytree(APP, app, ignore=shutil.ignore_patterns('build'))
            saved = app / 'build/sim/data'
            if not data:
                shutil.rmtree(saved, ignore_errors=True)
            y2app.simulate(app, script, Path(shots), files)
            return {path.name: path.read_text() for path in saved.iterdir() if path.name in ('books', 'marks', 'look')}

    def test_reading(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            (folder / 'internal/Books').mkdir(parents=True)
            (folder / 'sd').mkdir()
            (folder / 'internal/Books/a.epub').write_bytes(epub())
            (folder / 'internal/Books/long.txt').write_text('word ' * 30000)
            self.assertEqual(self.run_app(folder, False, 'wait 300; end')['books'].splitlines()[0].split('\t')[1:3], ['A Test & More', 'Ann Author, Bob'])
            # Open the second of all books, turn two pages, a fast spin counts once; set a bookmark; the text becomes larger.
            saved = self.run_app(folder, True, 'wait 200; select; wait 200; wheel 1; select; wait 500; louder; quieter; quieter; quieter; wait 300; wheel 3; wait 300; '
                                               'play; wait 100; select; wait 100; wheel 3; select; wait 100; select; wait 100; back; back; back; end')
            line = next(line for line in saved['books'].splitlines() if 'long' in line).split('\t')
            mark = saved['marks'].split('\t')
            self.assertGreater(int(line[4]), 0)
            self.assertLessEqual(int(line[4]), int(mark[2]))               # the page that holds the bookmark
            self.assertTrue(mark[4].startswith('word'), mark)
            self.assertEqual(saved['look'].split('\t')[0], '2')
            # Moved to the card: the place and the bookmark go along.
            (folder / 'sd/Books').mkdir()
            shutil.move(folder / 'internal/Books/long.txt', folder / 'sd/Books/long.txt')
            moved = self.run_app(folder, True, 'wait 300; select; wait 500; back; wait 100; end')
            there = next(line for line in moved['books'].splitlines() if line.startswith('sd/Books/long')).split('\t')
            self.assertEqual(there[4], line[4])
            # The card is out.
            shutil.rmtree(folder / 'sd')
            self.assertIn('sd/Books/long', self.run_app(folder, True, 'wait 300; select; wait 200; end')['books'])

    def test_nothing_there(self):
        with tempfile.TemporaryDirectory() as folder:
            # The guide is the only book: read to its end, it stays, and it makes room when there is another.
            read = 'wait 300; select; wait 300; select; wait 500; ' + 'quieter; ' * 30 + 'wait 300; back; wait 200; back; wait 100; wheel 1; select; wait 100; select; wait 100; end'
            guide = self.run_app(Path(folder), False, read)['books'].split('\t')
            self.assertEqual((guide[0], guide[5], guide[7]), ('Welcome to Books.md', '1000', '1'))
            books = Path(folder) / 'internal/Books'
            books.mkdir(parents=True)
            (books / 'a.txt').write_text('A book.')
            there = self.run_app(Path(folder), True, 'wait 300; select; wait 300; select; wait 500; end')['books'].splitlines()
            self.assertEqual([line.split('\t')[0] for line in there if line.split('\t')[6] == '2'], ['internal/Books/a.txt'])


if __name__ == '__main__':
    unittest.main()
