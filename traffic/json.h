/* SPDX-License-Identifier: Apache-2.0 */
/* Minimal JSON writer into a growing buffer. Pure code. Keys are NULL inside arrays. */
#ifndef MT_JSON_H
#define MT_JSON_H

#include <stddef.h>
#include <stdint.h>

#define MT_JSON_DEPTH 16

struct mt_json {
	char *buf;
	size_t len, cap;
	int depth;
	unsigned char has_item[MT_JSON_DEPTH];
	int err; /* sticky: out of memory or nesting too deep */
};

void json_init(struct mt_json *j);
void json_free(struct mt_json *j);
void json_obj_begin(struct mt_json *j, const char *key);
void json_obj_end(struct mt_json *j);
void json_arr_begin(struct mt_json *j, const char *key);
void json_arr_end(struct mt_json *j);
void json_str(struct mt_json *j, const char *key, const char *val);
void json_u64(struct mt_json *j, const char *key, uint64_t v);
void json_i64(struct mt_json *j, const char *key, int64_t v);
void json_num(struct mt_json *j, const char *key, double v); /* non-finite -> null */
void json_bool(struct mt_json *j, const char *key, int v);

#endif
