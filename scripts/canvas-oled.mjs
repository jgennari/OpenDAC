// Read the rendered software canvas in one browser round trip when timing controls.
export function readCanvasOled(page, right = true) {
    return page.evaluate(right => {
        const canvas = document.querySelector('#opendac');
        const { width, height } = canvas;
        const scale = Math.min(width / 1120, height / 516);
        const x = Math.floor((width - 1120 * scale) / 2 + (right ? 534 : 330) * scale);
        const y = Math.floor((height - 516 * scale) / 2 + 226 * scale);
        const context = canvas.getContext('2d');
        const image = context.getImageData(x, y, Math.ceil(256 * scale), Math.ceil(64 * scale));
        let pixels = '';
        let lit = 0;
        for (let row = 0; row < 32; row++) {
            for (let column = 0; column < 128; column++) {
                const offset = 4 * (Math.floor((2 * row + 1) * scale) * image.width
                    + Math.floor((2 * column + 1) * scale));
                const on = image.data[offset] > 150 && image.data[offset + 1] > 150 && image.data[offset + 2] > 150;
                pixels += on ? '1' : '0';
                lit += Number(on);
            }
        }
        return lit >= 16 && lit <= pixels.length - 16 ? pixels : null;
    }, right);
}
