# The same program as sieve.dzg.
LIMIT = 5_000_000
TIMES = 10


def cross_out(prime, limit):
    n = 2
    while n * n <= limit:
        if prime[n]:
            multiple = n * n
            while multiple <= limit:
                prime[multiple] = False
                multiple += n
        n += 1


def count(flags):
    found = 0
    for flag in flags:
        if flag:
            found += 1
    return found


def main():
    total = 0
    for _ in range(TIMES):
        prime = []
        for n in range(LIMIT + 1):
            prime.append(n >= 2)
        cross_out(prime, LIMIT)
        total += count(prime)
    print(total)


main()
