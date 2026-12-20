// OpenDAC freestanding bridge for the Apache-licensed OpenCore decoder.
#include "pvmp3_framedecoder.h"
#include "s_tmp3dec_file.h"
#include <stddef.h>

static_assert(sizeof(tmp3dec_file) <= 24000 && alignof(tmp3dec_file) <= 8);

// Placement construction starts the lifetime of the typed decoder state.
inline void *operator new(size_t, void *address) noexcept
{
    return address;
}

extern "C" void nano_mp3_reset(void *state)
{
    new (state) tmp3dec_file;
    tPVMP3DecoderExternal decoder{};
    pvmp3_InitDecoder(&decoder, state);
}

extern "C" unsigned nano_mp3_decode(void *state, const uint8_t *input, unsigned bytes,
                                    int16_t *pcm, void (*checkpoint)(void *), void *context, uint32_t period)
{
    tPVMP3DecoderExternal decoder{};
    decoder.pInputBuffer = const_cast<uint8_t *>(input);
    decoder.inputBufferCurrentLength = bytes;
    decoder.inputBufferMaxLength = bytes;
    decoder.outputFrameSize = 2304;
    decoder.crcEnabled = 1;
    decoder.equalizerType = flat;
    NanoMp3Service service{checkpoint, context, period};
    auto code = pvmp3_framedecoder(&decoder, state, service);
    if (code != NO_DECODING_ERROR || decoder.num_channels < 1 || decoder.num_channels > 2)
        return 0;
    int remaining = decoder.outputFrameSize / (32 * decoder.num_channels);
    while (remaining)
    {
        service();
        const auto n = pvmp3_synthesize(state, pcm, 1, service);
        if (n != 1)
            return 0;
        pcm += n * 32 * decoder.num_channels;
        remaining -= n;
    }
    return decoder.outputFrameSize / decoder.num_channels;
}
