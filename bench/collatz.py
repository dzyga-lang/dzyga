# The same program as collatz.dzg.
def steps(start):
    n = start
    count = 0
    while n != 1:
        if n % 2 == 0:
            n = n // 2
        else:
            n = 3 * n + 1
        count += 1
    return count


def main():
    best = 0
    i = 1
    while i < 1_000_000:
        count = steps(i)
        if count > best:
            best = count
        i += 1
    print(best)


main()
