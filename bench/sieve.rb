# The sieve of Eratosthenes: how many primes there are up to LIMIT.

LIMIT = 5_000_000
TIMES = 10

def cross_out(prime, limit)
  n = 2
  while n * n <= limit
    if prime[n]
      multiple = n * n
      while multiple <= limit
        prime[multiple] = false
        multiple += n
      end
    end
    n += 1
  end
end

def count(flags)
  found = 0
  for flag in flags
    found += 1 if flag
  end
  found
end

total = 0
for _ in 1..TIMES
  prime = []
  for n in 0..LIMIT
    prime << (n >= 2)
  end
  cross_out(prime, LIMIT)
  total += count(prime)
end
puts total
