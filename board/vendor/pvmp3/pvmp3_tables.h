/* ------------------------------------------------------------------
 * Copyright (C) 1998-2009 PacketVideo
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either
 * express or implied.
 * See the License for the specific language governing permissions
 * and limitations under the License.
 * -------------------------------------------------------------------
 */
/*
   Filename: pvmp3_tables.h

   Date: 09/21/2007

------------------------------------------------------------------------------
 REVISION HISTORY

 Description:
------------------------------------------------------------------------------
 INCLUDE DESCRIPTION

------------------------------------------------------------------------------
*/

#ifndef PVMP3_TABLES_H
#define PVMP3_TABLES_H

/*----------------------------------------------------------------------------
; INCLUDES
----------------------------------------------------------------------------*/

#include "pvmp3_dec_defs.h"
#include "pv_mp3_huffman.h"

/*----------------------------------------------------------------------------
; MACROS
; Define module specific macros here
----------------------------------------------------------------------------*/

/*----------------------------------------------------------------------------
; EXTERNAL VARIABLES REFERENCES
----------------------------------------------------------------------------*/

/*----------------------------------------------------------------------------
; DEFINES AND SIMPLE TYPEDEF'S
----------------------------------------------------------------------------*/
#define Qfmt_28(a) (int32(double(0x10000000)*a))

/*----------------------------------------------------------------------------
; SIMPLE TYPEDEF'S
----------------------------------------------------------------------------*/

/*----------------------------------------------------------------------------
; ENUMERATED TYPEDEF'S
----------------------------------------------------------------------------*/

/*----------------------------------------------------------------------------
; STRUCTURES TYPEDEF'S
----------------------------------------------------------------------------*/

typedef struct
{
    int16 l[23];
    uint8 s[14];  // OpenDAC: short bands end at 192, long bands at 576.
} mp3_scaleFactorBandIndex;



// OpenDAC: preserve each symbol and pack two code lengths per byte.
// The second group of 256 entries has lengths in [4,19].
template<unsigned N>
struct PackedHuffman {
    uint8 symbols[N];
    uint8 lengths[(N + 1) / 2];

    constexpr PackedHuffman(const uint16 (&raw)[N]) : symbols{}, lengths{} {
        for (unsigned i = 0; i < N; ++i) {
            symbols[i] = raw[i] >> 8;
            unsigned length = (raw[i] & 255) - 4 * (i >> 8);
            lengths[i / 2] |= (length & 15) << (4 * (i & 1));
        }
    }

    constexpr uint16 operator[](unsigned i) const {
        unsigned length = (lengths[i / 2] >> (4 * (i & 1))) & 15;
        return (symbols[i] << 8) | (length + 4 * (i >> 8));
    }

    constexpr bool matches(const uint16 (&raw)[N]) const {
        for (unsigned i = 0; i < N; ++i)
            if ((*this)[i] != raw[i]) return false;
        return true;
    }
};

/*----------------------------------------------------------------------------
; GLOBAL FUNCTION DEFINITIONS
; Function Prototype declaration
----------------------------------------------------------------------------*/

#ifdef __cplusplus
extern "C"
{
#endif

    extern const int32    mp3_s_freq[4][4];
    extern const int32    inv_sfreq[4];
    extern const int16    mp3_bitrate[3][15];
    extern const int32    power_one_third[513];

    extern const  mp3_scaleFactorBandIndex mp3_sfBandIndex[9];
    extern const int32 pqmfSynthWin[(HAN_SIZE/2) + 8];


    extern const uint16 huffTable_1[];
    extern const uint16 huffTable_2[];
    extern const uint16 huffTable_3[];
    extern const uint16 huffTable_5[];
    extern const uint16 huffTable_6[];
    extern const uint16 huffTable_7[];
    extern const uint16 huffTable_8[];
    extern const uint16 huffTable_9[];
    extern const PackedHuffman<96> huffTable_10;
    extern const PackedHuffman<116> huffTable_11;
    extern const PackedHuffman<134> huffTable_12;
    extern const PackedHuffman<491> huffTable_13;
    extern const PackedHuffman<421> huffTable_15;
    extern const PackedHuffman<465> huffTable_16;
    extern const PackedHuffman<478> huffTable_24;
    extern const uint16 huffTable_32[];
    extern const uint16 huffTable_33[];


#ifdef __cplusplus
}
#endif

/*----------------------------------------------------------------------------
; END
----------------------------------------------------------------------------*/

#endif
