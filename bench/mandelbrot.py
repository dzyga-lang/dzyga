# The same program as mandelbrot.dzg.
def point(cx, cy):
    x = 0.0
    y = 0.0
    i = 0
    while i < 200:
        xx = x * x
        yy = y * y
        if xx + yy > 4.0:
            return i
        y = 2.0 * x * y + cy
        x = xx - yy + cx
        i += 1
    return i


def main():
    total = 0
    row = 0
    while row < 1500:
        col = 0
        while col < 1500:
            cx = float(col) * 3.0 / 1500.0 - 2.0
            cy = float(row) * 3.0 / 1500.0 - 1.5
            total += point(cx, cy)
            col += 1
        row += 1
    print(total)


main()
