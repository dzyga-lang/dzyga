# The cost of `Int` checks: division, remainder, multiplication and addition in a loop.
def steps(start)
  n = start
  count = 0
  while n != 1
    if n % 2 == 0
      n = n / 2
    else
      n = 3 * n + 1
    end
    count += 1
  end
  count
end

best = 0
i = 1
while i < 1_000_000
  count = steps(i)
  best = count if count > best
  i += 1
end
puts best
