/* One photo, decoded small. `photo.rs` reads the headers and picks the sizes; this part decodes. */
#include <libavcodec/avcodec.h>
#include <libavutil/buffer.h>
#include <libswscale/swscale.h>
#include <errno.h>
#include <limits.h>

static void kept(void *owner, uint8_t *data) {
  (void)owner;
  (void)data; /* The caller's bytes. */
}

/* `data` has AV_INPUT_BUFFER_PADDING_SIZE zero bytes behind `size`. The middle `part_w` x `part_h`
 * 65536ths of the picture fill `out`, w x h RGBA. A photo that is cut short is shown as far as it goes. */
int rb_photo(uint8_t *data, int size, int kind, int lowres, int64_t max_pixels,
             uint32_t part_w, uint32_t part_h, uint8_t *out, int w, int h) {
  static const enum AVCodecID kinds[] = {AV_CODEC_ID_MJPEG, AV_CODEC_ID_PNG, AV_CODEC_ID_WEBP};
  if (!data || !out || size < 1 || size > INT_MAX - AV_INPUT_BUFFER_PADDING_SIZE || kind < 0 ||
      kind > 2 || w < 1 || h < 1 || w > 2048 || h > 2048 || part_w < 1 || part_w > 65536 ||
      part_h < 1 || part_h > 65536)
    return AVERROR(EINVAL);
  const AVCodec *codec = avcodec_find_decoder(kinds[kind]);
  if (!codec) return AVERROR_DECODER_NOT_FOUND;
  AVCodecContext *ctx = avcodec_alloc_context3(codec);
  AVFrame *frame = av_frame_alloc();
  AVPacket *packet = av_packet_alloc();
  struct SwsContext *scale = NULL;
  int r = AVERROR(ENOMEM);
  if (!ctx || !frame || !packet) goto done;
  /* Shared, not copied: a photo's file is large itself. */
  packet->buf = av_buffer_create(data, (size_t)size + AV_INPUT_BUFFER_PADDING_SIZE, kept, NULL,
                                 AV_BUFFER_FLAG_READONLY);
  if (!packet->buf) goto done;
  packet->data = data;
  packet->size = size;
  ctx->max_pixels = max_pixels;
  ctx->thread_count = 1;
  ctx->lowres = lowres < 0 ? 0 : lowres > codec->max_lowres ? codec->max_lowres : lowres;
  if ((r = avcodec_open2(ctx, codec, NULL)) < 0 || (r = avcodec_send_packet(ctx, packet)) < 0)
    goto done;
  r = avcodec_receive_frame(ctx, frame);
  if (r == AVERROR(EAGAIN) && (r = avcodec_send_packet(ctx, NULL)) >= 0)
    r = avcodec_receive_frame(ctx, frame);
  if (r < 0) goto done;
  if (frame->width < 1 || frame->height < 1) {
    r = AVERROR_INVALIDDATA;
    goto done;
  }
  int fw = (int)(((int64_t)frame->width * part_w) >> 16), fh = (int)(((int64_t)frame->height * part_h) >> 16);
  if (fw < 1) fw = 1;
  if (fh < 1) fh = 1;
  /* Even offsets keep 4:2:0 chroma aligned with its luma. */
  frame->crop_left = (size_t)((frame->width - fw) / 2 & ~1);
  frame->crop_top = (size_t)((frame->height - fh) / 2 & ~1);
  frame->crop_right = (size_t)(frame->width - fw) - frame->crop_left;
  frame->crop_bottom = (size_t)(frame->height - fh) - frame->crop_top;
  if ((r = av_frame_apply_cropping(frame, AV_FRAME_CROP_UNALIGNED)) < 0) goto done;
  int shrink = frame->width >= w && frame->height >= h;
  scale = sws_getContext(frame->width, frame->height, frame->format, w, h, AV_PIX_FMT_RGBA,
                         (shrink ? SWS_LANCZOS : SWS_BICUBIC) | SWS_ACCURATE_RND |
                             SWS_FULL_CHR_H_INT | SWS_FULL_CHR_H_INP,
                         NULL, NULL, NULL);
  if (!scale) {
    r = AVERROR(ENOMEM);
    goto done;
  }
  uint8_t *dest[4] = {out};
  int stride[4] = {w * 4};
  r = sws_scale(scale, (const uint8_t *const *)frame->data, frame->linesize, 0, frame->height, dest, stride);
done:
  sws_freeContext(scale);
  av_packet_free(&packet);
  av_frame_free(&frame);
  avcodec_free_context(&ctx);
  return r == AVERROR(ENOMEM) ? -1 : r < 0 ? -2 : 0;
}
