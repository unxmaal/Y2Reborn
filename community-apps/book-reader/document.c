/* Makes chapters: of text given piece by piece, and of whole HTML and FB2 documents. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "markup.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DEEP 64                      /* elements inside one another */
#define ANCHORS_MAX 50000

void chapter_free(chapter *c) {
    free(c->text); free(c->names); free(c->blocks); free(c->anchors);
    *c = (chapter){0};
}

/* ---- Text and blocks ---- */

static void put_bytes(chapter *c, const char *bytes, size_t size) {
    if (c->size + size + 1 > c->room) c->text = must(realloc(c->text, c->room = (c->size + size + 1) * 2));
    memcpy(c->text + c->size, bytes, size);
    c->text[c->size += size] = 0;
}
static block *new_block(builder *b, block_kind kind) {
    chapter *c = b->c;
    c->blocks = grown(c->blocks, c->count, &c->block_room, sizeof(*c->blocks));
    block *made = &c->blocks[c->count++];
    *made = (block){.start = (uint32_t)c->size, .end = (uint32_t)c->size, .kind = (uint8_t)kind, .level = b->now.level, .indent = b->now.indent,
                    .centre = b->now.centre, .gap = b->gap, .as_is = b->now.as_is, .item = *b->bullet || b->now.row};
    b->gap = b->blank = b->space = false;
    return made;
}
static void mark(builder *b, bool *is, bool wanted, char on) {
    if (*is == wanted) return;
    char m = wanted ? on : (char)(on + 1);
    put_bytes(b->c, &m, 1);
    *is = wanted;
}
/* Small raised digits, so that the number of a note isn't read as part of the word. */
static unsigned raised(unsigned code) {
    static const unsigned short digits[] = {0x2070, 0xB9, 0xB2, 0xB3, 0x2074, 0x2075, 0x2076, 0x2077, 0x2078, 0x2079};
    return code >= '0' && code <= '9' ? digits[code - '0'] : code;
}
void put_character(builder *b, unsigned code) {
    char bytes[4];
    bool white = code == ' ' || (code >= '\t' && code <= '\r');
    if (b->now.hidden || (code < ' ' && !white) || code == 0xFEFF || code == 0x200B) return;
    if (white && !(b->now.as_is && b->open)) {
        if (b->open && b->c->text[b->c->size - 1] != '\n') b->space = true;
        if (!b->now.as_is || code == '\n') return;
    }
    if (b->now.as_is && code == '\n') { end_line(b); return; }
    if (b->now.as_is && code == '\t') { for (int i = 0; i < 4; i++) put_character(b, ' '); return; }
    if (code == 0xA0 && !b->open) { b->blank = true; return; }       /* an empty paragraph, or an indent made by hand */
    if (!b->open) {
        new_block(b, b->now.level ? HEADING : TEXT);
        b->open = true;
        if (*b->bullet) put_bytes(b->c, b->bullet, strlen(b->bullet));
        *b->bullet = 0;
    }
    bool bold = b->now.bold && !b->now.level, italic = b->now.italic;
    if (b->bold && !bold) mark(b, &b->bold, false, BOLD_ON);         /* the space belongs to neither */
    if (b->italic && !italic) mark(b, &b->italic, false, ITALIC_ON);
    if (b->space) { put_bytes(b->c, " ", 1); b->space = false; }
    mark(b, &b->bold, bold, BOLD_ON);
    mark(b, &b->italic, italic, ITALIC_ON);
    put_bytes(b->c, bytes, (size_t)put_utf8(bytes, b->now.raised ? raised(code) : code));
}
void put_text(builder *b, const char *from, const char *to) { while (from < to) put_character(b, next_character(&from, to)); }
void end_line(builder *b) {
    if (b->now.hidden) return;
    if (!b->open) { b->gap = true; return; }
    put_bytes(b->c, "\n", 1);
    b->space = false;
}
void end_block(builder *b) {
    if (!b->open) {
        if (b->blank) b->gap = true;
        b->blank = false;
        return;
    }
    chapter *c = b->c;
    block *last = &c->blocks[c->count - 1];
    last->end = (uint32_t)c->size;
    while (last->end > last->start && c->text[last->end - 1] == '\n') { last->end--; b->gap = true; }
    b->open = b->bold = b->italic = b->space = false;
}
void put_rule(builder *b) { end_block(b); if (!b->now.hidden) new_block(b, RULE); }
void put_picture(builder *b, const char *name) {
    end_block(b);
    if (b->now.hidden || !*name) return;
    block *made = new_block(b, PICTURE);
    put_bytes(b->c, name, strlen(name));
    made->end = (uint32_t)b->c->size;
}
void put_anchor(builder *b, const char *name) {
    chapter *c = b->c;
    size_t size = strlen(name) + 1;
    if (size == 1 || c->anchor_count >= ANCHORS_MAX) return;
    if (c->names_size + size > c->names_room) c->names = must(realloc(c->names, c->names_room = (c->names_size + size) * 2));
    memcpy(c->names + c->names_size, name, size);
    c->anchors = grown(c->anchors, c->anchor_count, &c->anchor_room, sizeof(*c->anchors));
    c->anchors[c->anchor_count++] = (anchor){.at = (uint32_t)c->size, .name = (uint32_t)c->names_size};
    c->names_size += size;
}

/* ---- Documents ---- */

typedef struct { char name[24]; manner before; int list, number; } element;      /* `list`: 1 with dots, 2 with numbers */
typedef struct {
    builder b;
    element in[DEEP];
    int deep, lost;                  /* `lost`: opened deeper than that */
    int sections;                    /* FB2: how deep its chapters lie */
    const char *base;
    const styles *styles;
} reader;

static bool one_of(const char *name, const char *all) {       /* `all`: " p div " */
    char spaced[32];
    snprintf(spaced, sizeof(spaced), " %s ", name);
    return strstr(all, spaced) != NULL;
}
#define VOID " br hr img image input link meta col empty-line area base wbr source embed "
#define BLOCKS " p div h1 h2 h3 h4 h5 h6 li ul ol dl dt dd blockquote section article aside header footer main nav table tr caption figure " \
               "figcaption pre address center body title subtitle epigraph cite poem stanza v text-author annotation image "
#define HIDDEN " head script template binary description "

static void apply(manner *now, const style *s) {
    now->bold = s->bold || (now->bold && !s->light);
    now->italic = s->italic || (now->italic && !s->upright);
    now->centre |= s->centre;
    now->hidden |= s->hidden;
}
static void apply_classes(reader *r, const piece *tag, bool is_block) {
    char classes[256], *rest;
    if (r->styles && r->styles->count && attribute(tag, "class", classes, sizeof(classes)))
        for (char *name = strtok_r(classes, " \t\r\n", &rest); name; name = strtok_r(NULL, " \t\r\n", &rest))
            for (int i = 0; i < r->styles->count; i++) {
                const style *s = &r->styles->all[i];
                if (strcmp(s->name, name)) continue;
                apply(&r->b.now, s);
                if (is_block && s->gap) r->b.gap = true;
            }
    if (attribute(tag, "style", classes, sizeof(classes))) {
        char rule[280];
        styles own = {0};
        int size = snprintf(rule, sizeof(rule), ".x{%s}", classes);
        read_styles(&own, rule, rule + (size < (int)sizeof(rule) ? size : (int)sizeof(rule) - 1));
        if (own.count) apply(&r->b.now, own.all);
        free(own.all);
    }
}
static void begin_item(reader *r) {
    element *list = NULL;
    for (int i = r->deep; i-- > 0 && !list;) if (r->in[i].list) list = &r->in[i];
    if (list && list->list == 2) snprintf(r->b.bullet, sizeof(r->b.bullet), "%d. ", ++list->number % 10000);
    else snprintf(r->b.bullet, sizeof(r->b.bullet), "• ");
}
static void close_element(reader *r, const char *name) {
    if (one_of(name, BLOCKS)) end_block(&r->b);
    if (r->lost) { r->lost--; return; }
    int at = r->deep;
    while (at-- > 0 && strcmp(r->in[at].name, name)) {}
    if (at < 0) return;
    if (r->in[at].name[0] == 's' && !strcmp(name, "section")) r->sections--;
    r->b.now = r->in[at].before;
    r->deep = at;
}
/* HTML may leave out "</p>" and "</li>". */
static void close_left_open(reader *r, const char *name, bool is_block) {
    const char *last = r->deep ? r->in[r->deep - 1].name : "";
    if (is_block && !strcmp(last, "p")) { close_element(r, "p"); last = r->deep ? r->in[r->deep - 1].name : ""; }
    if (one_of(name, " li dt dd tr td th ") && (!strcmp(last, name) || (one_of(name, " td th ") && one_of(last, " td th ")) ||
                                                (one_of(name, " dt dd ") && one_of(last, " dt dd "))))
        close_element(r, last);
}
static void change_manner(reader *r, const char *name, bool is_block) {
    manner *now = &r->b.now;
    bool fiction = r->sections > 0 || !strcmp(name, "title");        /* FB2, where "title" and "cite" are blocks */
    if (one_of(name, " b strong th dt ")) now->bold = true;
    if (one_of(name, " i em dfn var emphasis epigraph text-author ") || (!strcmp(name, "cite") && !is_block)) now->italic = true;
    if (one_of(name, " center ")) now->centre = true;
    if (one_of(name, HIDDEN)) now->hidden = true;
    if (!strcmp(name, "tr")) now->row = true;
    if (!strcmp(name, "pre")) now->as_is = true;
    if (one_of(name, " sup ")) now->raised = true;
    if (name[0] == 'h' && name[1] >= '1' && name[1] <= '6' && !name[2]) now->level = (uint8_t)(name[1] - '0');
    if (fiction && !strcmp(name, "title")) now->level = (uint8_t)(r->sections < 1 ? 1 : r->sections > 6 ? 6 : r->sections);
    if (!strcmp(name, "subtitle")) now->level = 4;
    if (one_of(name, " blockquote dd epigraph poem ul ol ") || (is_block && !strcmp(name, "cite")))
        now->indent = now->indent < 5 ? now->indent + 1 : 5;
    if (one_of(name, " blockquote figure poem stanza epigraph pre ") || (is_block && !strcmp(name, "cite"))) r->b.gap = true;
}
static void open_picture(reader *r, const piece *tag) {
    char link[1024], name[1024];
    if (!attribute(tag, "src", link, sizeof(link)) && !attribute(tag, "href", link, sizeof(link))) return;
    if (*link == '#') put_picture(&r->b, link + 1);                  /* FB2: inside the document */
    else if (resolve(r->base, link, name, sizeof(name), NULL, 0)) put_picture(&r->b, name);
}
static void open_element(reader *r, const piece *tag, bool fb2) {
    const char *name = tag->name;
    bool is_block = one_of(name, BLOCKS) && (fb2 || !one_of(name, " cite title "));
    char id[256];
    if (is_block) end_block(&r->b);
    close_left_open(r, name, is_block);
    if (attribute(tag, "id", id, sizeof(id)) || (!strcmp(name, "a") && attribute(tag, "name", id, sizeof(id)))) put_anchor(&r->b, id);
    if (!strcmp(name, "br")) end_line(&r->b);
    if (!strcmp(name, "empty-line")) r->b.gap = true;
    if (!strcmp(name, "hr")) put_rule(&r->b);
    if (one_of(name, " img image ")) open_picture(r, tag);
    if (one_of(name, " td th ") && r->b.open) put_text(&r->b, "&#160; ", "&#160; " + 7);
    if (one_of(name, VOID) || tag->empty) return;
    if (r->deep == DEEP) { r->lost++; return; }
    element *e = &r->in[r->deep++];
    *e = (element){.before = r->b.now, .list = !strcmp(name, "ul") ? 1 : !strcmp(name, "ol") ? 2 : 0};
    memcpy(e->name, name, sizeof(e->name));
    if (fb2 && !strcmp(name, "section")) r->sections++;
    change_manner(r, name, is_block);
    apply_classes(r, tag, is_block);
    if (!strcmp(name, "li")) begin_item(r);
}
void read_document(chapter *c, const char *data, size_t size, const char *base, const styles *css) {
    reader *r = must(calloc(1, sizeof(*r)));
    markup m = {data, data + size};
    piece got;
    bool fb2 = false;
    r->b.c = c;
    r->base = base;
    r->styles = css;
    while (next_piece(&m, &got)) {
        if (got.kind == WORDS) put_text(&r->b, got.from, got.to);
        else if (got.kind == CLOSED) close_element(r, got.name);
        else {
            if (!strcmp(got.name, "fictionbook")) fb2 = true;
            if (!strcmp(got.name, "body") && !fb2) {          /* a head that never ended */
                while (r->deep && strcmp(r->in[r->deep - 1].name, "html")) { r->b.now = r->in[--r->deep].before; }
            }
            open_element(r, &got, fb2);
        }
    }
    end_block(&r->b);
    if (!c->text) put_bytes(c, "", 0);
    free(r);
}
