/* SPDX-License-Identifier: Apache-2.0 */
#include "json.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void json_init(struct mt_json *j) { memset(j, 0, sizeof(*j)); }
void json_free(struct mt_json *j) { free(j->buf); memset(j, 0, sizeof(*j)); }

static void put(struct mt_json *j, const char *s, size_t n)
{
	if (j->err) return;
	if (j->len + n + 1 > j->cap) {
		size_t nc = j->cap ? j->cap * 2 : 1024;
		char *nb;
		while (nc < j->len + n + 1) nc *= 2;
		nb = realloc(j->buf, nc);
		if (!nb) { j->err = 1; return; }
		j->buf = nb;
		j->cap = nc;
	}
	memcpy(j->buf + j->len, s, n);
	j->len += n;
	j->buf[j->len] = 0;
}

static void put_str(struct mt_json *j, const char *s) { put(j, s, strlen(s)); }

static void put_string(struct mt_json *j, const char *s)
{
	char tmp[8];

	put(j, "\"", 1);
	for (; *s; s++) {
		unsigned char c = (unsigned char)*s;
		switch (c) {
		case '"': put_str(j, "\\\""); break;
		case '\\': put_str(j, "\\\\"); break;
		case '\n': put_str(j, "\\n"); break;
		case '\t': put_str(j, "\\t"); break;
		case '\r': put_str(j, "\\r"); break;
		default:
			if (c < 0x20) { snprintf(tmp, sizeof(tmp), "\\u%04x", c); put_str(j, tmp); }
			else put(j, (const char *)&c, 1);
		}
	}
	put(j, "\"", 1);
}

/* comma between siblings, then the key when inside an object */
static void item(struct mt_json *j, const char *key)
{
	if (j->depth > 0 && j->depth <= MT_JSON_DEPTH) {
		if (j->has_item[j->depth - 1]) put(j, ",", 1);
		j->has_item[j->depth - 1] = 1;
	}
	if (key) { put_string(j, key); put(j, ":", 1); }
}

static void open_(struct mt_json *j, const char *key, char c)
{
	item(j, key);
	put(j, &c, 1);
	if (j->depth >= MT_JSON_DEPTH) { j->err = 1; return; }
	j->has_item[j->depth++] = 0;
}

static void close_(struct mt_json *j, char c)
{
	if (j->depth > 0) j->depth--;
	put(j, &c, 1);
	if (j->depth == 0) put(j, "\n", 1);
}

void json_obj_begin(struct mt_json *j, const char *key) { open_(j, key, '{'); }
void json_obj_end(struct mt_json *j) { close_(j, '}'); }
void json_arr_begin(struct mt_json *j, const char *key) { open_(j, key, '['); }
void json_arr_end(struct mt_json *j) { close_(j, ']'); }
void json_str(struct mt_json *j, const char *key, const char *val) { item(j, key); put_string(j, val ? val : ""); }

void json_u64(struct mt_json *j, const char *key, uint64_t v)
{
	char t[32];
	item(j, key);
	snprintf(t, sizeof(t), "%llu", (unsigned long long)v);
	put_str(j, t);
}

void json_i64(struct mt_json *j, const char *key, int64_t v)
{
	char t[32];
	item(j, key);
	snprintf(t, sizeof(t), "%lld", (long long)v);
	put_str(j, t);
}

void json_num(struct mt_json *j, const char *key, double v)
{
	char t[40];
	item(j, key);
	if (!isfinite(v)) { put_str(j, "null"); return; }
	snprintf(t, sizeof(t), "%.9g", v);
	put_str(j, t);
}

void json_bool(struct mt_json *j, const char *key, int v) { item(j, key); put_str(j, v ? "true" : "false"); }
