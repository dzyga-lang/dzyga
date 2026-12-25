# The same program as matrix.dzg.
SIZE = 300
TIMES = 8


def multiply(a, b, to, size):
    for row in range(size):
        for column in range(size):
            total = 0.0
            for k in range(size):
                total += a[row * size + k] * b[k * size + column]
            to.append(total)


def main():
    a = []
    b = []
    for n in range(SIZE * SIZE):
        a.append(float(n % 7) + 0.5)
        b.append(float(n % 5) - 1.5)
    total = 0.0
    for n in range(TIMES):
        product = []
        multiply(a, b, product, SIZE)
        total += product[n * SIZE + 3]
    print(total)


main()
