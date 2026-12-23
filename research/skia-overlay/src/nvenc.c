/* One GL texture to H.264 through NVENC, for the Linux/NVIDIA run only. The
 * texture is registered with the encoder; no pixel passes through the CPU.
 * Needs the MIT-licensed nv-codec-headers (NV_CODEC_HEADERS, see build.rs). */
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ffnvcodec/nvEncodeAPI.h"

typedef struct {
    void *lib, *encoder;
    NV_ENCODE_API_FUNCTION_LIST api;
    NV_ENC_INPUT_RESOURCE_OPENGL_TEX input;
    NV_ENC_REGISTERED_PTR registered;
    NV_ENC_OUTPUT_PTR output;
    uint32_t width, height;
} Encoder;

static int fail(char *error, const char *what, int code) {
    snprintf(error, 256, "%s: NVENC status %d", what, code);
    return 0;
}

void nvenc_close(Encoder *e) {
    if (!e) return;
    if (e->encoder) {
        if (e->output) e->api.nvEncDestroyBitstreamBuffer(e->encoder, e->output);
        if (e->registered) e->api.nvEncUnregisterResource(e->encoder, e->registered);
        e->api.nvEncDestroyEncoder(e->encoder);
    }
    if (e->lib) dlclose(e->lib);
    free(e);
}

static int open_encoder(Encoder *e, uint32_t texture, char *error) {
    typedef NVENCSTATUS(NVENCAPI * Create)(NV_ENCODE_API_FUNCTION_LIST *);
    int s;
    e->lib = dlopen("libnvidia-encode.so.1", RTLD_NOW);
    Create create = e->lib ? (Create)dlsym(e->lib, "NvEncodeAPICreateInstance") : NULL;
    if (!create) return fail(error, "libnvidia-encode", -1);
    e->api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
    if ((s = create(&e->api))) return fail(error, "create instance", s);

    /* Device type OpenGL: the encoder uses the context current on this thread. */
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS session = {.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER};
    session.deviceType = NV_ENC_DEVICE_TYPE_OPENGL;
    session.apiVersion = NVENCAPI_VERSION;
    if ((s = e->api.nvEncOpenEncodeSessionEx(&session, &e->encoder))) return fail(error, "open session", s);

    NV_ENC_PRESET_CONFIG preset = {.version = NV_ENC_PRESET_CONFIG_VER, .presetCfg = {.version = NV_ENC_CONFIG_VER}};
    s = e->api.nvEncGetEncodePresetConfigEx(e->encoder, NV_ENC_CODEC_H264_GUID, NV_ENC_PRESET_P4_GUID,
        NV_ENC_TUNING_INFO_HIGH_QUALITY, &preset);
    if (s) return fail(error, "preset", s);
    NV_ENC_CONFIG config = preset.presetCfg;
    config.gopLength = 60;
    config.frameIntervalP = 1; /* every call returns its own picture */
    config.rcParams.enableLookahead = 0;
    config.rcParams.rateControlMode = NV_ENC_PARAMS_RC_VBR;
    config.rcParams.averageBitRate = 12000000;
    config.rcParams.maxBitRate = 20000000;
    NV_ENC_CONFIG_H264_VUI_PARAMETERS *vui = &config.encodeCodecConfig.h264Config.h264VUIParameters;
    vui->videoSignalTypePresentFlag = 1;
    vui->videoFormat = 5;
    vui->colourDescriptionPresentFlag = 1;
    vui->colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709; /* limited range */
    vui->transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
    vui->colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;

    NV_ENC_INITIALIZE_PARAMS init = {.version = NV_ENC_INITIALIZE_PARAMS_VER};
    init.encodeGUID = NV_ENC_CODEC_H264_GUID;
    init.presetGUID = NV_ENC_PRESET_P4_GUID;
    init.tuningInfo = NV_ENC_TUNING_INFO_HIGH_QUALITY;
    init.encodeWidth = init.darWidth = init.maxEncodeWidth = e->width;
    init.encodeHeight = init.darHeight = init.maxEncodeHeight = e->height;
    init.frameRateNum = 30;
    init.frameRateDen = 1;
    init.enablePTD = 1;
    init.encodeConfig = &config;
    if ((s = e->api.nvEncInitializeEncoder(e->encoder, &init))) return fail(error, "initialize", s);

    e->input.texture = texture;
    e->input.target = 0x0DE1;
    NV_ENC_REGISTER_RESOURCE resource = {.version = NV_ENC_REGISTER_RESOURCE_VER};
    resource.resourceType = NV_ENC_INPUT_RESOURCE_TYPE_OPENGL_TEX;
    resource.width = e->width;
    resource.height = e->height;
    resource.pitch = e->width * 4;
    resource.resourceToRegister = &e->input;
    resource.bufferFormat = NV_ENC_BUFFER_FORMAT_ABGR; /* bytes R, G, B, A */
    resource.bufferUsage = NV_ENC_INPUT_IMAGE;
    if ((s = e->api.nvEncRegisterResource(e->encoder, &resource))) return fail(error, "register texture", s);
    e->registered = resource.registeredResource;

    NV_ENC_CREATE_BITSTREAM_BUFFER output = {.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER};
    if ((s = e->api.nvEncCreateBitstreamBuffer(e->encoder, &output))) return fail(error, "bitstream", s);
    e->output = output.bitstreamBuffer;
    return 1;
}

Encoder *nvenc_open(uint32_t width, uint32_t height, uint32_t texture, char *error) {
    Encoder *e = calloc(1, sizeof *e);
    if (!e) return NULL;
    e->width = width;
    e->height = height;
    if (open_encoder(e, texture, error)) return e;
    nvenc_close(e);
    return NULL;
}

/* Appends one access unit to `file`; its size, or 0. Mapping waits for the GL
 * work already submitted on the texture (nvEncodeAPI.h, nvEncMapInputResource). */
size_t nvenc_encode(Encoder *e, uint64_t index, FILE *file, char *error) {
    int s;
    size_t size = 0;
    NV_ENC_MAP_INPUT_RESOURCE map = {.version = NV_ENC_MAP_INPUT_RESOURCE_VER};
    map.registeredResource = e->registered;
    if ((s = e->api.nvEncMapInputResource(e->encoder, &map))) return fail(error, "map", s);
    NV_ENC_PIC_PARAMS picture = {.version = NV_ENC_PIC_PARAMS_VER};
    picture.inputBuffer = map.mappedResource;
    picture.bufferFmt = map.mappedBufferFmt;
    picture.inputWidth = e->width;
    picture.inputHeight = e->height;
    picture.outputBitstream = e->output;
    picture.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
    picture.inputTimeStamp = index;
    if ((s = e->api.nvEncEncodePicture(e->encoder, &picture))) {
        fail(error, "encode", s);
    } else {
        NV_ENC_LOCK_BITSTREAM lock = {.version = NV_ENC_LOCK_BITSTREAM_VER};
        lock.outputBitstream = e->output;
        if ((s = e->api.nvEncLockBitstream(e->encoder, &lock))) {
            fail(error, "lock", s);
        } else {
            size = fwrite(lock.bitstreamBufferPtr, 1, lock.bitstreamSizeInBytes, file);
            e->api.nvEncUnlockBitstream(e->encoder, e->output);
        }
    }
    e->api.nvEncUnmapInputResource(e->encoder, map.mappedResource);
    return size;
}
