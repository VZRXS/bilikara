# Cast session regression fixtures

All files are synthetic and contain no captured media. Tests read them as checked in;
no FFmpeg program is needed at test time.

| File | Content |
| --- | --- |
| `keyframes-30s.mp4` | Black H.264 video, 160x90, 30 fps, two B frames, closed GOPs of two seconds, 30 seconds |
| `audio-30s.m4a` | Stereo 440 Hz AAC tone, 30 seconds |
| `long-gop-12s.mp4` | Black H.264 video, 160x90, 30 fps, two B frames, 12 seconds, keyframes only at 0 s and 10 s |

The first two are separate inputs of the cast muxer. They cover a seek to a position
that is not a keyframe, where the actual start differs from the requested one. The long
GOP covers copied video with L1 audio processing in live delivery and in a regenerated
file.

They were generated with FFmpeg's lavfi color and sine sources and `+faststart`:

- `keyframes-30s.mp4`: libx264 `-g 60 -keyint_min 60 -sc_threshold 0 -bf 2 -threads 1`
- `audio-30s.m4a`: stereo AAC, 64 kbit/s
- `long-gop-12s.mp4`: libx264 `-preset veryfast -g 300 -keyint_min 300 -sc_threshold 0
  -bf 2 -threads 1 -pix_fmt yuv420p`
